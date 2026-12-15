"""Keep the official list prices converted at the current USD/CNY rate.

The rate is fetched at most once per source day. When it moves, every model
priced from a USD row gets a new price version effective now: existing facts
keep the version they were charged with, and only facts recorded afterwards use
the new rate. That is a handful of INSERTs, never an UPDATE over history.

Models priced in CNY (DeepSeek, Tencent) are skipped, and so is any model whose
stored version was set by hand to something other than the official table: the
loop only replaces a version it recognises as its own output.

The loop is best-effort. A failed fetch keeps yesterday's rate and is retried
on the next tick; nothing here can break report reads.
"""

from __future__ import annotations

import asyncio
from datetime import UTC, datetime
from decimal import Decimal, InvalidOperation
from typing import Any, Protocol

import httpx
from loguru import logger

from agent_server.core.model_usage import SOURCE_TIME_ZONE, UsagePrice
from agent_server.core.usage_pricing import (
    FALLBACK_RATE,
    OFFICIAL_PRICES,
    RATE_SCALE,
    OfficialPrice,
    peak_rates,
)
from agent_server.core.utc import utc_now
from agent_server.infra.redis_coordinator import RedisCoordinator

DEFAULT_INTERVAL_SECONDS = 6 * 60 * 60
LOCK_NAME = "usage-fx"
RATE_URL = "https://open.er-api.com/v6/latest/USD"
FETCH_TIMEOUT_SECONDS = 8.0


class UsageRateRepository(Protocol):
    async def get_model_usage_rate(self, source_day: str) -> Decimal | None: ...

    async def save_model_usage_rate(
        self, source_day: str, usd_cny: Decimal, *, fetched_at: str
    ) -> bool: ...

    async def repricing_owners(self) -> list[str]: ...

    async def list_model_usage_prices(self, user_id: str) -> list[Any]: ...

    async def save_model_usage_price(self, user_id: str, price: UsagePrice) -> Any: ...


def _source_day() -> str:
    """The Asia/Shanghai date, matching how usage days are bucketed."""
    return datetime.now(UTC).astimezone(SOURCE_TIME_ZONE).date().isoformat()


def parse_rate(payload: Any) -> Decimal | None:
    """Read the CNY rate out of the provider payload, or None when unusable."""
    if not isinstance(payload, dict) or payload.get("result") != "success":
        return None
    try:
        value = Decimal(str(payload["rates"]["CNY"]))
    except (KeyError, TypeError, InvalidOperation):
        return None
    if not Decimal(1) < value < Decimal(20):
        return None
    return value.quantize(Decimal("0.000001"))


class UsageRateLoop:
    def __init__(
        self,
        store: UsageRateRepository,
        coordinator: RedisCoordinator,
        *,
        interval_seconds: float = DEFAULT_INTERVAL_SECONDS,
        transport: httpx.AsyncBaseTransport | None = None,
    ) -> None:
        self._store = store
        self._coordinator = coordinator
        self._interval_seconds = max(60.0, interval_seconds)
        self._transport = transport

    async def run(self) -> None:
        while True:
            try:
                await self.run_once()
            except Exception as exc:  # noqa: BLE001 - keep the loop alive
                logger.warning("usage rate refresh deferred error={}", exc)
            await asyncio.sleep(self._interval_seconds)

    async def run_once(self) -> Decimal:
        """Refresh today's rate and reprice USD models when it moved."""
        day = _source_day()
        async with self._coordinator.lock(LOCK_NAME, timeout_seconds=30):
            stored = await self._store.get_model_usage_rate(day)
            if stored is not None:
                return stored
            fetched = await self._fetch()
            if fetched is None:
                logger.warning("usage rate unavailable day={}", day)
                return await self._store.get_model_usage_rate(day) or FALLBACK_RATE
            await self._store.save_model_usage_rate(day, fetched, fetched_at=utc_now())
            await self._reprice(fetched)
            logger.info("usage rate recorded day={} usd_cny={}", day, fetched)
            return fetched

    async def _fetch(self) -> Decimal | None:
        try:
            async with httpx.AsyncClient(
                timeout=FETCH_TIMEOUT_SECONDS, transport=self._transport
            ) as client:
                response = await client.get(RATE_URL)
                response.raise_for_status()
                return parse_rate(response.json())
        except (httpx.HTTPError, ValueError) as exc:
            logger.warning("usage rate fetch failed error={}", exc)
            return None

    async def _reprice(self, rate: Decimal) -> None:
        """Give every USD model a fresh version at the new rate."""
        for user_id in await self._store.repricing_owners():
            current = {
                entry.model: entry.versions[0] if entry.versions else None
                for entry in await self._store.list_model_usage_prices(user_id)
            }
            for model, official in OFFICIAL_PRICES.items():
                if official.cny or model not in current:
                    continue
                wanted = official.rates(rate)
                version = current[model]
                if version is not None and version.rates == wanted:
                    continue
                if version is not None and not _looks_official(version.rates, official):
                    # Someone set this by hand; leave their number alone.
                    continue
                await self._store.save_model_usage_price(
                    user_id,
                    UsagePrice(
                        model=model,
                        rates=wanted,
                        peak=peak_rates(official, rate),
                    ),
                )


def _looks_official(rates: Any, official: OfficialPrice) -> bool:
    """True when `rates` is this table converted at some plausible rate.

    A hand-entered price rarely keeps the provider's exact ratios across all
    four fields, so re-deriving the rate from the input price and comparing the
    whole row is enough to tell the loop's own output from a manual override.
    """
    if official.input <= 0:
        return False
    implied = rates.input / official.input
    if not Decimal(1) < implied < Decimal(20):
        return False
    expected = official.rates(implied)
    tolerance = RATE_SCALE * 2
    return all(
        abs(getattr(rates, field) - getattr(expected, field)) <= tolerance
        for field in ("input", "output", "cacheRead", "cacheWrite")
    )
