"""Tests for the host health sampler behind ``system.metrics``.

The sampler reads sysfs directly, so these tests point it at a fake tree instead
of the real one: a machine without a battery, a machine whose fan node is not
populated, and the caching contract the phone relies on.
"""

from __future__ import annotations

import asyncio
from pathlib import Path

import pytest

from connector.local import system_metrics
from connector.local.system_metrics import SystemMetricsSampler


def _write(path: Path, value: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(f"{value}\n", encoding="ascii")


@pytest.fixture
def fake_sys(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    """A two-fan laptop with a CPU/GPU temperature pair and a battery."""
    hwmon = tmp_path / "hwmon"
    cpu = hwmon / "hwmon6"
    _write(cpu / "name", "legion_hwmon")
    _write(cpu / "temp1_input", "73000")
    _write(cpu / "temp1_label", "CPU Temperature")
    _write(cpu / "temp2_input", "47000")
    _write(cpu / "temp2_label", "GPU Temperature")
    _write(cpu / "fan1_input", "2500")
    _write(cpu / "fan2_input", "2700")

    # A Wi-Fi controller runs far cooler; it must not become the headline value.
    wifi = hwmon / "hwmon10"
    _write(wifi / "name", "mt7921_phy0")
    _write(wifi / "temp1_input", "42000")

    power = tmp_path / "power_supply"
    _write(power / "BAT0" / "uevent", "POWER_SUPPLY_CAPACITY=64")

    proc = tmp_path / "proc"
    _write(
        proc / "stat",
        "cpu  100 0 100 800 0 0 0 0 0 0\ncpu0 50 0 50 400 0 0 0 0 0 0",
    )
    _write(
        proc / "meminfo",
        "MemTotal:       16000000 kB\nMemFree:         6000000 kB\nMemAvailable:   10000000 kB",
    )

    monkeypatch.setattr(system_metrics, "_HWMON_ROOT", hwmon)
    monkeypatch.setattr(system_metrics, "_POWER_SUPPLY_ROOT", power)
    monkeypatch.setattr(system_metrics, "_PROC_STAT", proc / "stat")
    monkeypatch.setattr(system_metrics, "_PROC_MEMINFO", proc / "meminfo")
    return tmp_path


def test_reads_cpu_and_gpu_temperature_separately(fake_sys: Path) -> None:
    sampler = SystemMetricsSampler(ttl_seconds=0)
    payload = asyncio.run(sampler.collect())
    assert payload["temperature"] == {
        "celsius": 73.0,
        "cpuCelsius": 73.0,
        "gpuCelsius": 47.0,
    }


def test_reads_every_fan_and_reports_the_fastest(fake_sys: Path) -> None:
    sampler = SystemMetricsSampler(ttl_seconds=0)
    payload = asyncio.run(sampler.collect())
    assert payload["fans"] == {"rpm": 2700, "perFanRpm": [2500, 2700]}


def test_memory_uses_available_not_free(fake_sys: Path) -> None:
    sampler = SystemMetricsSampler(ttl_seconds=0)
    memory = asyncio.run(sampler.collect())["memory"]
    assert memory["totalBytes"] == 16_000_000 * 1024
    assert memory["usedBytes"] == 6_000_000 * 1024
    assert memory["percent"] == pytest.approx(37.5, abs=0.1)


def test_cpu_percent_uses_the_delta_between_samples(fake_sys: Path) -> None:
    sampler = SystemMetricsSampler(ttl_seconds=0)
    first = asyncio.run(sampler.collect())["cpu"]
    assert isinstance(first["cores"], int)

    # First sample: 1000 total ticks, 800 idle. Advance to 1200 total and 900
    # idle, so 200 ticks elapsed of which 100 were idle: 50 % busy.
    _write(fake_sys / "proc" / "stat", "cpu  150 0 150 900 0 0 0 0 0 0")
    sampler._previous_cpu_at -= 1.0  # widen the window past the minimum
    second = asyncio.run(sampler.collect())["cpu"]
    assert second["percent"] == pytest.approx(50.0, abs=0.5)


def test_missing_battery_and_fans_degrade_to_none(
    fake_sys: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """A desktop tower has neither; the rest of the sample must survive."""
    hwmon = fake_sys / "hwmon"
    for path in sorted(hwmon.rglob("fan*_input")):
        path.unlink()
    monkeypatch.setattr(system_metrics.psutil, "sensors_battery", lambda: None)
    payload = asyncio.run(SystemMetricsSampler(ttl_seconds=0).collect())
    assert payload["fans"] is None
    assert payload["battery"] is None
    assert payload["cpu"] is not None
    assert payload["memory"] is not None


def test_unreadable_fan_node_is_treated_as_absent(
    fake_sys: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """``0`` is what an unpopulated hwmon node reports, not a real speed."""
    hwmon = fake_sys / "hwmon"
    for path in sorted(hwmon.rglob("fan*_input")):
        _write(path, "0")
    payload = asyncio.run(SystemMetricsSampler(ttl_seconds=0).collect())
    assert payload["fans"] is None


def test_sample_is_cached_within_the_ttl(fake_sys: Path) -> None:
    sampler = SystemMetricsSampler(ttl_seconds=60)
    first = asyncio.run(sampler.collect())
    second = asyncio.run(sampler.collect())
    assert first is second


def test_cache_expires_after_the_ttl(fake_sys: Path) -> None:
    sampler = SystemMetricsSampler(ttl_seconds=0)
    first = asyncio.run(sampler.collect())
    second = asyncio.run(sampler.collect())
    assert first is not second


def test_concurrent_callers_share_one_read(fake_sys: Path, monkeypatch) -> None:
    """A burst of phone polls must touch sysfs once, not once per caller."""
    sampler = SystemMetricsSampler(ttl_seconds=60)
    calls = 0
    original = sampler._read

    def counting_read():
        nonlocal calls
        calls += 1
        return original()

    monkeypatch.setattr(sampler, "_read", counting_read)

    async def burst():
        return await asyncio.gather(*(sampler.collect() for _ in range(8)))

    results = asyncio.run(burst())
    assert calls == 1
    assert all(result is results[0] for result in results)


def test_survives_a_completely_absent_sys_tree(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """Containers and unusual hosts may expose nothing; the call still answers."""
    monkeypatch.setattr(system_metrics, "_HWMON_ROOT", tmp_path / "absent")
    monkeypatch.setattr(system_metrics, "_POWER_SUPPLY_ROOT", tmp_path / "absent")
    monkeypatch.setattr(system_metrics, "_PROC_STAT", tmp_path / "absent" / "stat")
    monkeypatch.setattr(system_metrics, "_PROC_MEMINFO", tmp_path / "absent" / "meminfo")
    monkeypatch.setattr(system_metrics.psutil, "sensors_battery", lambda: None)
    payload = asyncio.run(SystemMetricsSampler(ttl_seconds=0).collect())
    assert payload["temperature"] is None
    assert payload["fans"] is None
    assert payload["battery"] is None
    # psutil still answers memory and CPU on any real platform.
    assert payload["memory"] is not None
