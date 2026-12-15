"""Price every model that has usage at the provider's official list rate.

Rates are stored as CNY per 1M tokens. USD list prices are converted with the
rate recorded for today, so the number saved here is the same one the daily
refresh loop would produce. DeepSeek and Tencent publish in CNY and are entered
as-is, including DeepSeek's peak/off-peak split.

The first version saved for a model backfills its unpriced history, so one run
prices every past fact. Re-running is a no-op when nothing changed.

Usage: python -m scripts.price_official --user usr_... [--dry-run]
"""

from __future__ import annotations

import argparse
import asyncio
import sys
from decimal import Decimal

from agent_server.core.model_usage import UsagePrice
from agent_server.core.usage_pricing import (
    OFFICIAL_PRICES,
    peak_rates,
)
from agent_server.infra.db.engine import build_engine, read_connection
from agent_server.infra.repositories.model_usage_report import (
    ModelUsageReportRepositoryMixin,
)
from agent_server.services.usage_rates import UsageRateLoop


class _Repo(ModelUsageReportRepositoryMixin):
    def __init__(self, engine) -> None:
        self._engine = engine


async def _models_with_usage(repo: _Repo, user_id: str) -> list[str]:
    from sqlalchemy import func, select

    from agent_server.infra.db.schema import model_usage_records as records

    async with read_connection(repo._engine) as conn:
        rows = await conn.execute(
            select(records.c.model)
            .where(records.c.user_id == user_id, records.c.model.is_not(None))
            .group_by(records.c.model)
            .order_by(func.count().desc())
        )
        return list(rows.scalars())


async def _today_rate(repo: _Repo, user_id: str) -> Decimal:
    """Today's stored rate, fetching it once if the loop has not run yet."""
    loop = UsageRateLoop(repo, repo._coordinator)
    return await loop.run_once()


class _Coordinator:
    """The script runs alone, so the lock is a no-op."""

    class _Ctx:
        async def __aenter__(self) -> None:
            return None

        async def __aexit__(self, *exc: object) -> bool:
            return False

    def lock(self, name: str, *, timeout_seconds: float = 300) -> _Ctx:
        return self._Ctx()


async def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--user", required=True)
    parser.add_argument("--rate", help="override the USD/CNY rate")
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args()

    engine = build_engine()
    repo = _Repo(engine)
    repo._coordinator = _Coordinator()
    try:
        used = await _models_with_usage(repo, args.user)
        missing = [model for model in used if model not in OFFICIAL_PRICES]
        if missing:
            print(f"no official price for: {', '.join(missing)}", file=sys.stderr)
            return 1
        rate = Decimal(args.rate) if args.rate else await _today_rate(repo, args.user)
        print(f"USD/CNY {rate}")
        for model in used:
            official = OFFICIAL_PRICES[model]
            price = UsagePrice(
                model=model,
                rates=official.rates(rate),
                peak=peak_rates(official, rate),
            )
            if args.dry_run:
                print(f"{model:32} {price.rates} peak={price.peak is not None}")
                continue
            version = await repo.save_model_usage_price(args.user, price)
            print(f"{model:32} {version.id}")
        if not args.dry_run:
            print(f"priced {len(used)} models at {rate}")
        return 0
    finally:
        await engine.dispose()


if __name__ == "__main__":
    raise SystemExit(asyncio.run(main()))
