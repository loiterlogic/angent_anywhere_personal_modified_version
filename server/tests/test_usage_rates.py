"""The daily FX refresh: fetch once, store once, and only reprice USD models.

No test here touches the network: the transport is a stub, and the rate row is
seeded directly so the loop's own fetch path is exercised separately.
"""

from __future__ import annotations

import asyncio
from datetime import UTC, datetime
from decimal import Decimal

import httpx
from test_backend_mvp import make_client

from agent_server.core.model_usage import UsageRecord
from agent_server.core.usage_pricing import (
    OFFICIAL_PRICES,
)
from agent_server.services.usage_rates import UsageRateLoop, parse_rate

USER = "usage-rate-test"


class _Lock:
    async def __aenter__(self) -> None:
        return None

    async def __aexit__(self, *exc: object) -> bool:
        return False


class _Coordinator:
    def lock(self, name: str, *, timeout_seconds: float = 300) -> _Lock:
        return _Lock()


def _transport(rate: str, *, ok: bool = True) -> httpx.MockTransport:
    def handler(_request: httpx.Request) -> httpx.Response:
        if not ok:
            return httpx.Response(503, json={"result": "error"})
        return httpx.Response(
            200,
            json={
                "result": "success",
                "time_last_update_utc": "Thu, 10 Dec 2026 00:02:32 +0000",
                "rates": {"CNY": float(rate)},
            },
        )

    return httpx.MockTransport(handler)


def _seed(client, model: str = "gpt-6.2-sol") -> None:
    store = client.app.state.store
    asyncio.run(store.create_user(user_id=USER, password="secret", role="admin"))
    record = UsageRecord(
        id="fx-event",
        tool="dsh",
        origin="native",
        at=datetime(2026, 12, 10, 2, tzinfo=UTC),
        precision="call",
        model=model,
        inputTokens=1_000_000,
        calls=1,
    )
    asyncio.run(store.ingest_model_usage(USER, [record]))


def test_parse_rate_rejects_unusable_payloads() -> None:
    assert parse_rate({"result": "success", "rates": {"CNY": 7.1}}) == Decimal(
        "7.100000"
    )
    assert parse_rate({"result": "error"}) is None
    assert parse_rate({"result": "success", "rates": {}}) is None
    assert parse_rate({"result": "success", "rates": {"CNY": 0}}) is None
    assert parse_rate({"result": "success", "rates": {"CNY": "abc"}}) is None
    assert parse_rate(None) is None


def test_rate_is_fetched_once_per_day_and_prices_usd_models(tmp_path):
    client = make_client(tmp_path)
    _seed(client)
    store = client.app.state.store

    loop = UsageRateLoop(store, _Coordinator(), transport=_transport("7.2"))
    rate = asyncio.run(loop.run_once())
    assert rate == Decimal("7.200000")

    official = OFFICIAL_PRICES["gpt-6.2-sol"]
    expected = official.rates(Decimal("7.200000"))
    versions = asyncio.run(store.list_model_usage_prices(USER))
    stored = {entry.model: entry.versions[0] for entry in versions}
    assert stored["gpt-6.2-sol"].rates == expected
    assert stored["gpt-6.2-sol"].peak is None

    # A second run on the same day must not fetch again: the stored rate wins.
    def explode(_request: httpx.Request) -> httpx.Response:
        raise AssertionError("the rate must not be fetched twice in one day")

    again = UsageRateLoop(store, _Coordinator(), transport=httpx.MockTransport(explode))
    assert asyncio.run(again.run_once()) == Decimal("7.200000")


def test_a_moved_rate_creates_a_new_version_without_repricing_history(tmp_path):
    client = make_client(tmp_path)
    _seed(client)
    store = client.app.state.store
    loop = UsageRateLoop(store, _Coordinator(), transport=_transport("7.0"))
    asyncio.run(loop._reprice(Decimal("7.0")))

    report = client.get(
        "/api/v2/usage/report",
        headers={"Authorization": f"Bearer {_token(USER)}"},
        params={"period": "all"},
    )
    assert report.status_code == 200, report.text
    before = Decimal(report.json()["totals"]["costCny"])
    assert before > 0

    asyncio.run(loop._reprice(Decimal("8.0")))

    entry = next(
        item
        for item in asyncio.run(store.list_model_usage_prices(USER))
        if item.model == "gpt-6.2-sol"
    )
    assert len(entry.versions) == 2, "a moved rate must add a version, not rewrite one"
    assert entry.versions[0].rates == OFFICIAL_PRICES["gpt-6.2-sol"].rates(
        Decimal("8.000000")
    )

    after = client.get(
        "/api/v2/usage/report",
        headers={"Authorization": f"Bearer {_token(USER)}"},
        params={"period": "all"},
    )
    assert Decimal(after.json()["totals"]["costCny"]) == before, (
        "facts recorded before the rate moved keep their original charge"
    )


def test_a_hand_set_price_is_never_overwritten(tmp_path):
    client = make_client(tmp_path)
    _seed(client)
    store = client.app.state.store
    store_headers = {"Authorization": f"Bearer {_token(USER)}"}
    manual = client.put(
        "/api/v2/usage/price",
        headers=store_headers,
        json={
            "model": "gpt-6.2-sol",
            "rates": {"input": "1", "output": "1", "cacheRead": "1", "cacheWrite": "1"},
        },
    )
    assert manual.status_code == 200, manual.text

    asyncio.run(UsageRateLoop(store, _Coordinator())._reprice(Decimal("8.0")))

    entry = next(
        item
        for item in asyncio.run(store.list_model_usage_prices(USER))
        if item.model == "gpt-6.2-sol"
    )
    assert len(entry.versions) == 1
    assert entry.versions[0].rates.input == Decimal(1)


def test_cny_models_ignore_the_rate(tmp_path):
    client = make_client(tmp_path)
    _seed(client, model="deepseek-v4.1-flash")
    store = client.app.state.store

    asyncio.run(UsageRateLoop(store, _Coordinator())._reprice(Decimal("9.9")))

    entry = next(
        item
        for item in asyncio.run(store.list_model_usage_prices(USER))
        if item.model == "deepseek-v4.1-flash"
    )
    # The loop leaves CNY-priced models to the explicit pricing run.
    assert entry.versions == []


def test_a_failed_fetch_keeps_the_previous_rate(tmp_path):
    client = make_client(tmp_path)
    _seed(client)
    store = client.app.state.store
    asyncio.run(
        store.save_model_usage_rate("2000-01-01", Decimal("7.05"), fetched_at="x")
    )

    loop = UsageRateLoop(store, _Coordinator(), transport=_transport("7.2", ok=False))
    assert asyncio.run(loop.run_once()) == Decimal("7.050000")


def _token(user_id: str) -> str:
    from agent_server.core.auth import create_user_access_token

    return create_user_access_token(user_id)
