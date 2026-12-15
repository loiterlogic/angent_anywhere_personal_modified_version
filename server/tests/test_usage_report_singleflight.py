import asyncio
from typing import cast

import pytest

from agent_server.core.model_usage_report import ModelUsageReport
from agent_server.infra.repositories.model_usage_report import (
    _REPORT_CACHE_ENTRIES,
    ModelUsageReportRepositoryMixin,
)


class ReportStore(ModelUsageReportRepositoryMixin):
    def __init__(self):
        self._init_usage_reports()
        self.calls = 0
        self.active = 0
        self.peak = 0
        self.started = asyncio.Queue()
        self.release = asyncio.Event()

    async def _build_usage_report(self, user_id, **_kwargs):
        self.calls += 1
        call = self.calls
        self.active += 1
        self.peak = max(self.peak, self.active)
        self.started.put_nowait(call)
        try:
            await self.release.wait()
            return cast(ModelUsageReport, (user_id, call))
        finally:
            self.active -= 1

    async def read(self, user_id="bench"):
        return await self.get_model_usage_report(
            user_id, period="all", time_zone="UTC", from_date=None,
            to_date=None, filters={},
        )


def test_overlapping_reads_share_work_and_one_cancelled_waiter_does_not_stop_it():
    async def run():
        store = ReportStore()
        tasks = [asyncio.create_task(store.read()) for _ in range(12)]
        assert await store.started.get() == 1
        tasks[0].cancel()
        with pytest.raises(asyncio.CancelledError):
            await tasks[0]
        store.release.set()
        assert await asyncio.gather(*tasks[1:]) == [("bench", 1)] * 11
        assert await store.read() == ("bench", 1)
        assert store.calls == 1
        await store._close_usage_reports()

    asyncio.run(run())


def test_invalidation_excludes_old_flight_from_new_reads_and_cache():
    async def run():
        store = ReportStore()
        old = asyncio.create_task(store.read())
        assert await store.started.get() == 1
        store.invalidate_usage_report_cache()
        new = asyncio.create_task(store.read())
        assert await store.started.get() == 2
        store.release.set()
        assert await old == ("bench", 1)
        assert await new == ("bench", 2)
        assert await store.read() == ("bench", 2)
        await store._close_usage_reports()

    asyncio.run(run())


def test_cancelled_last_waiter_releases_slot_and_later_request_retries():
    async def run():
        store = ReportStore()
        old = asyncio.create_task(store.read())
        assert await store.started.get() == 1
        old.cancel()
        with pytest.raises(asyncio.CancelledError):
            await old
        new = asyncio.create_task(store.read())
        assert await store.started.get() == 2
        assert store.active == 1
        store.release.set()
        assert await new == ("bench", 2)
        await store._close_usage_reports()
        assert not store._usage_report_flights

    asyncio.run(run())


def test_expensive_queries_and_cache_are_bounded_and_store_local():
    async def run():
        store = ReportStore()
        readers = [asyncio.create_task(store.read(str(i))) for i in range(_REPORT_CACHE_ENTRIES + 2)]
        assert await store.started.get() == 1
        assert await store.started.get() == 2
        assert store.started.empty()
        store.release.set()
        await asyncio.gather(*readers)
        assert store.peak == 2
        assert len(store._usage_report_cache) == _REPORT_CACHE_ENTRIES
        another = ReportStore()
        another.release.set()
        assert await another.read("0") == ("0", 1)
        assert await store.read("0") == ("0", _REPORT_CACHE_ENTRIES + 3)
        await store._close_usage_reports()
        await another._close_usage_reports()

    asyncio.run(run())
