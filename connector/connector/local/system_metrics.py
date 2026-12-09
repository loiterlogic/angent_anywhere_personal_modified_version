"""Host health sampling for the ``system.metrics`` connector RPC method.

Backs the device health card in the phone clients (see
``docs/api/device-metrics.md``). The Connector is the only process that can
read the work machine's sensors, so the Server forwards the call and never
samples anything itself.

Cost matters here: this runs on the machine the user is working on, and the
phone polls it while its device page is open. So the sampler

* reads the same sources GNOME's Vitals extension reads (``hwmon`` and
  ``power_supply`` sysfs nodes) instead of shelling out to ``sensors``,
* never opens a subprocess on the request path,
* caches every sensor read for a short window so a burst of phone polls, or a
  poll that races a desktop refresh, reads the filesystem once,
* computes CPU load from the delta between two ``/proc/stat`` samples, which
  is far cheaper than ``psutil.cpu_percent(interval=...)`` blocking the worker.

Every source is optional. A machine without a battery or without a readable
fan node returns ``None`` for that field rather than failing the whole call,
because the phone renders whatever it received.
"""

from __future__ import annotations

import asyncio
import os
import sys
import time
from dataclasses import dataclass
from pathlib import Path
from typing import Any

import psutil

# A phone polls a few times a minute at most; anything faster is a burst that
# should share one read. Kept small so a hand-driven refresh still feels live.
SAMPLE_TTL_SECONDS = 2.0

# Below this, two /proc/stat samples are too close together for the ratio to
# mean anything, and a short blocking psutil sample is the better answer.
_MIN_CPU_WINDOW_SECONDS = 0.2
_COLD_CPU_INTERVAL_SECONDS = 0.1

_HWMON_ROOT = Path("/sys/class/hwmon")
_POWER_SUPPLY_ROOT = Path("/sys/class/power_supply")
_PROC_STAT = Path("/proc/stat")
_PROC_MEMINFO = Path("/proc/meminfo")

# Labels the Legion/ROG-style embedded controllers publish, and the generic
# hwmon names that carry the same meaning. Matched case-insensitively as
# substrings, so "CPU Temperature" and "cpu" both resolve to the CPU reading.
_CPU_TEMP_LABELS = ("cpu", "tctl", "tccd", "package", "core")
_GPU_TEMP_LABELS = ("gpu", "amdgpu", "nouveau", "nvidia")

# Sensors we would rather not report as "the" temperature: NVMe and Wi-Fi
# controllers are usually the coolest reading on a laptop and would make the
# card look idle while the CPU is hot.
_IGNORED_TEMP_DRIVERS = frozenset({"nvme", "mt7921_phy0", "iwlwifi", "spd5118"})


@dataclass(slots=True)
class _CpuTimes:
    total: float
    idle: float


@dataclass(slots=True)
class _Sample:
    captured_at: float
    payload: dict[str, Any]


class SystemMetricsSampler:
    """Reads host health, memoising the result for ``ttl_seconds``.

    Not thread-safe by design: callers run it on the Connector's event loop and
    the blocking file reads are pushed to a worker thread by :meth:`collect`.
    """

    def __init__(self, *, ttl_seconds: float = SAMPLE_TTL_SECONDS) -> None:
        self._ttl_seconds = ttl_seconds
        self._cached: _Sample | None = None
        self._lock = asyncio.Lock()
        # Primed here so the first request already reports a real CPU delta
        # instead of the 0 % a cold counter reports. One file read at startup.
        self._previous_cpu: _CpuTimes | None = _read_cpu_times()
        self._previous_cpu_at = time.monotonic()
        # psutil keeps its own previous reading; priming it makes the fallback
        # path below return a delta rather than 0 % on the very first request.
        psutil.cpu_percent(interval=None)

    async def collect(self) -> dict[str, Any]:
        """Return the cached sample when fresh, else read the host once."""
        now = time.monotonic()
        cached = self._cached
        if cached is not None and now - cached.captured_at < self._ttl_seconds:
            return cached.payload

        async with self._lock:
            # A concurrent caller may have refreshed while this one waited.
            cached = self._cached
            now = time.monotonic()
            if cached is not None and now - cached.captured_at < self._ttl_seconds:
                return cached.payload
            payload = await asyncio.to_thread(self._read)
            self._cached = _Sample(captured_at=time.monotonic(), payload=payload)
            return payload

    # -- reading -----------------------------------------------------------

    def _read(self) -> dict[str, Any]:
        return {
            "capturedAt": _utc_now_iso(),
            "cpu": self._cpu(),
            "memory": self._memory(),
            "battery": self._battery(),
            "temperature": self._temperature(),
            "fans": self._fans(),
            "platform": {"system": sys.platform},
        }

    def _cpu(self) -> dict[str, Any] | None:
        current = _read_cpu_times()
        if current is None:
            return None
        now = time.monotonic()
        previous = self._previous_cpu
        elapsed = now - self._previous_cpu_at
        self._previous_cpu = current
        self._previous_cpu_at = now
        percent: float | None = None
        if previous is not None:
            total_delta = current.total - previous.total
            idle_delta = current.idle - previous.idle
            # Too short a window (a second request inside the same tick) makes
            # the ratio noise, so fall through to the blocking reading below.
            if total_delta > 0 and elapsed >= _MIN_CPU_WINDOW_SECONDS:
                percent = max(0.0, min(100.0, (total_delta - idle_delta) / total_delta * 100.0))
        if percent is None:
            # Cold start, or two samples inside one scheduler tick. This runs in
            # a worker thread, so the 100 ms blocking sample costs no event-loop
            # time and happens at most once per short window.
            try:
                percent = float(psutil.cpu_percent(interval=_COLD_CPU_INTERVAL_SECONDS))
            except (OSError, RuntimeError):
                return None
        return {"percent": round(percent, 1), "cores": os.cpu_count() or None}

    def _memory(self) -> dict[str, Any] | None:
        values = _read_meminfo()
        if values is not None:
            total, available = values
            used = max(0, total - available)
            return {
                "totalBytes": total,
                "usedBytes": used,
                "percent": round(used / total * 100.0, 1) if total else None,
            }
        try:
            memory = psutil.virtual_memory()
        except (OSError, RuntimeError):
            return None
        return {
            "totalBytes": int(memory.total),
            "usedBytes": int(memory.total - memory.available),
            "percent": round(float(memory.percent), 1),
        }

    def _battery(self) -> dict[str, Any] | None:
        try:
            battery = psutil.sensors_battery()
        except (OSError, RuntimeError, AttributeError):
            return None
        if battery is None:
            return None
        seconds_left = battery.secsleft
        # psutil reports sentinel negatives for "charging" and "unlimited".
        remaining = int(seconds_left) if seconds_left >= 0 else None
        return {
            "percent": round(float(battery.percent), 1),
            "plugged": bool(battery.power_plugged),
            "secondsRemaining": remaining,
        }

    def _temperature(self) -> dict[str, Any] | None:
        readings = _hwmon_temperatures()
        if not readings:
            return None
        cpu = _pick_temperature(readings, _CPU_TEMP_LABELS, prefer_drivers=("legion_hwmon", "k10temp", "coretemp"))
        gpu = _pick_temperature(readings, _GPU_TEMP_LABELS)
        # The headline number is the CPU package temperature, which is what the
        # top-bar widget shows and what the user is asking about.
        primary = cpu if cpu is not None else max(reading.value for reading in readings)
        return {
            "celsius": round(primary, 1),
            "cpuCelsius": round(cpu, 1) if cpu is not None else None,
            "gpuCelsius": round(gpu, 1) if gpu is not None else None,
        }

    def _fans(self) -> dict[str, Any] | None:
        readings = _hwmon_fans()
        if not readings:
            return None
        rpms = sorted(readings.values())
        return {
            # The card shows one number; on multi-fan laptops the fastest fan is
            # the one under load, and the list stays available for detail views.
            "rpm": int(max(rpms)),
            "perFanRpm": [int(value) for value in rpms],
        }


# -- sysfs helpers ---------------------------------------------------------


def _utc_now_iso() -> str:
    from datetime import UTC, datetime

    return datetime.now(UTC).isoformat().replace("+00:00", "Z")


def _read_text(path: Path) -> str | None:
    try:
        return path.read_text(encoding="ascii", errors="replace").strip()
    except OSError:
        return None


def _read_int(path: Path) -> int | None:
    raw = _read_text(path)
    if raw is None:
        return None
    try:
        return int(raw)
    except ValueError:
        return None


def _read_cpu_times() -> _CpuTimes | None:
    raw = _read_text(_PROC_STAT)
    if raw is None:
        return None
    first = raw.splitlines()[0] if raw else ""
    fields = first.split()
    if len(fields) < 5 or fields[0] != "cpu":
        return None
    try:
        values = [float(value) for value in fields[1:]]
    except ValueError:
        return None
    # user nice system idle iowait irq softirq steal ...
    idle = values[3] + (values[4] if len(values) > 4 else 0.0)
    return _CpuTimes(total=sum(values), idle=idle)


def _read_meminfo() -> tuple[int, int] | None:
    raw = _read_text(_PROC_MEMINFO)
    if raw is None:
        return None
    total_kb: int | None = None
    available_kb: int | None = None
    for line in raw.splitlines():
        key, _, rest = line.partition(":")
        if key == "MemTotal":
            total_kb = _parse_kb(rest)
        elif key == "MemAvailable":
            available_kb = _parse_kb(rest)
        if total_kb is not None and available_kb is not None:
            break
    if total_kb is None or available_kb is None or total_kb <= 0:
        return None
    return total_kb * 1024, available_kb * 1024


def _parse_kb(rest: str) -> int | None:
    parts = rest.split()
    if not parts:
        return None
    try:
        return int(parts[0])
    except ValueError:
        return None


def _hwmon_dirs() -> list[Path]:
    try:
        return sorted(_HWMON_ROOT.iterdir())
    except OSError:
        return []


def _hwmon_driver_name(directory: Path) -> str:
    return (_read_text(directory / "name") or directory.name).lower()


@dataclass(frozen=True, slots=True)
class _Temperature:
    driver: str
    label: str
    celsius: float


def _hwmon_temperatures() -> list[_Temperature]:
    """Return every readable temperature input, tagged with its driver."""
    readings: list[_Temperature] = []
    for directory in _hwmon_dirs():
        driver = _hwmon_driver_name(directory)
        if driver in _IGNORED_TEMP_DRIVERS:
            continue
        try:
            entries = sorted(directory.glob("temp*_input"))
        except OSError:
            continue
        for entry in entries:
            milli = _read_int(entry)
            if milli is None or milli <= 0:
                continue
            label = _read_text(entry.with_name(entry.name.replace("_input", "_label"))) or ""
            readings.append(_Temperature(driver=driver, label=label.lower(), celsius=milli / 1000.0))
    return readings


def _pick_temperature(
    readings: list[_Temperature],
    needles: tuple[str, ...],
    *,
    prefer_drivers: tuple[str, ...] = (),
) -> float | None:
    for driver in prefer_drivers:
        for reading in readings:
            if reading.driver == driver:
                return reading.celsius
    for reading in readings:
        haystack = f"{reading.label} {reading.driver}"
        if any(needle in haystack for needle in needles):
            return reading.celsius
    return None


def _hwmon_fans() -> dict[str, int]:
    """Return ``fanN -> rpm`` for every readable fan input."""
    readings: dict[str, int] = {}
    for directory in _hwmon_dirs():
        try:
            entries = sorted(directory.glob("fan*_input"))
        except OSError:
            continue
        for entry in entries:
            rpm = _read_int(entry)
            # An unpopulated fan node reads 0; treat it as absent so the card
            # does not claim the machine is fanless-but-running at 0 rpm.
            if rpm is None or rpm <= 0:
                continue
            readings[f"{directory.name}/{entry.stem}"] = rpm
    return readings


__all__ = ["SAMPLE_TTL_SECONDS", "SystemMetricsSampler"]
