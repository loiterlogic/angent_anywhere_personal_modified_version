"""Tests for the host power control behind ``system.power.*``.

These stay host-independent: the capability probes are asserted for shape,
and the round trip only runs where the host actually has the tool.
"""

from __future__ import annotations

import asyncio
import shutil
import sys

import pytest

from connector.local.power import PowerUnavailableError, SystemPowerControl


def _run(coroutine):
    return asyncio.run(coroutine)


def test_state_reports_platform_and_capabilities() -> None:
    state = _run(SystemPowerControl().state({}))
    assert state["platform"] == sys.platform
    assert set(state["supported"]) == {"inhibit", "displayOff", "profile"}
    assert isinstance(state["inhibited"], bool)
    assert state["inhibited"] is False
    assert state["inhibitSince"] is None


def test_inhibit_requires_boolean() -> None:
    with pytest.raises(PowerUnavailableError) as excinfo:
        _run(SystemPowerControl().set_inhibit({"active": "yes"}))
    assert excinfo.value.code == "invalid_argument"


@pytest.mark.parametrize("profile", ["turbo", "", "PERFORMANCE", None])
def test_profile_rejects_unknown_names(profile: object) -> None:
    with pytest.raises(PowerUnavailableError) as excinfo:
        _run(SystemPowerControl().set_profile({"profile": profile}))
    assert excinfo.value.code == "invalid_argument"


@pytest.mark.skipif(
    sys.platform != "linux" or shutil.which("systemd-inhibit") is None,
    reason="needs systemd-inhibit on Linux",
)
def test_inhibit_round_trip_holds_and_releases_the_child() -> None:
    control = SystemPowerControl()

    async def scenario():
        held = await control.set_inhibit({"active": True})
        assert held["inhibited"] is True
        assert held["inhibitSince"] is not None
        process = control._inhibit.process
        released = await control.set_inhibit({"active": False})
        return process, released

    process, released = _run(scenario())
    assert released["inhibited"] is False
    assert released["inhibitSince"] is None
    # The lock is the child process: it must be gone once the inhibit is off.
    assert process.returncode is not None


@pytest.mark.skipif(
    sys.platform != "linux" or shutil.which("systemd-inhibit") is None,
    reason="needs systemd-inhibit on Linux",
)
def test_dead_inhibit_child_is_not_reported_as_held() -> None:
    control = SystemPowerControl()

    async def scenario():
        await control.set_inhibit({"active": True})
        control._inhibit.process.kill()
        await control._inhibit.process.wait()
        return await control.state({})

    state = _run(scenario())
    assert state["inhibited"] is False