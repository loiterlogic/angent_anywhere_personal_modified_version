"""Keep the model-usage report cache warm.

The phone and the DSH plugin both read `/usage/report` over a high-latency
link, and every usage upload invalidates the report cache, so the first open
after an upload always paid for the aggregation. This loop rebuilds the
unfiltered report in the background: the periods a client opens first right
after a write, and every period on a slower tick.

Best effort by construction: nothing here may fail a request, a write or a
shutdown, so every failure is logged and the loop keeps going.
"""

from __future__ import annotations

import asyncio
import logging
import time
from typing import Protocol

logger = logging.getLogger(__name__)

HOT_PERIODS: tuple[str, ...] = ("today", "7d")
COLD_PERIODS: tuple[str, ...] = ("30d", "90d", "all")


class UsageReportStore(Protocol):
    """The narrow slice of the store this loop needs."""

    def usage_report_invalidated_event(self) -> asyncio.Event: ...

    async def warm_usage_report_cache(self, *, periods: tuple[str, ...]) -> None: ...


class UsageReportWarmer:
    def __init__(
        self,
        store: UsageReportStore,
        *,
        interval_seconds: float,
        debounce_seconds: float = 2.0,
        hot_periods: tuple[str, ...] = HOT_PERIODS,
        cold_periods: tuple[str, ...] = COLD_PERIODS,
    ) -> None:
        self._store = store
        self._interval = max(interval_seconds, 1.0)
        self._debounce = max(debounce_seconds, 0.0)
        self._hot = hot_periods
        self._cold = cold_periods
        self._task: asyncio.Task[None] | None = None

    def start(self) -> None:
        if self._task is None:
            self._task = asyncio.create_task(self.run(), name="usage-report-warmer")

    async def stop(self) -> None:
        task, self._task = self._task, None
        if task is None:
            return
        task.cancel()
        await asyncio.gather(task, return_exceptions=True)

    async def run(self) -> None:
        invalidated = self._store.usage_report_invalidated_event()
        next_full = time.monotonic()
        while True:
            try:
                timeout = max(next_full - time.monotonic(), 0.0)
                await asyncio.wait_for(invalidated.wait(), timeout=timeout)
                # Coalesce the burst of invalidations one upload produces.
                await asyncio.sleep(self._debounce)
                invalidated.clear()
                await self._store.warm_usage_report_cache(periods=self._hot)
                continue
            except TimeoutError:
                next_full = time.monotonic() + self._interval
                await self._store.warm_usage_report_cache(periods=self._hot + self._cold)
            except asyncio.CancelledError:
                raise
            except Exception:  # a warmer must never take the app down
                logger.warning("usage report warm cycle failed", exc_info=True)
                await asyncio.sleep(max(self._debounce, 0.5))
