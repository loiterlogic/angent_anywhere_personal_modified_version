"""Account-scoped model usage writes, price versions and display settings."""

from __future__ import annotations

from bisect import bisect_right
from collections import defaultdict
from decimal import Decimal
from typing import Any
from uuid import uuid4

from sqlalchemy import Text, any_, bindparam, func, insert, select, update
from sqlalchemy.dialects.postgresql import ARRAY
from sqlalchemy.dialects.postgresql import insert as pg_insert
from sqlalchemy.ext.asyncio import AsyncConnection, AsyncEngine

from agent_server.core.model_usage import (
    COUNTS,
    SOURCE_TIME_ZONE,
    UsageChannel,
    UsageDisplay,
    UsageGroup,
    UsageModelPrice,
    UsagePrice,
    UsagePriceVersion,
    UsageRecord,
    UsageSettings,
    record_charge,
    usage_session_key,
)
from agent_server.infra.db.engine import closing_connection, read_connection
from agent_server.infra.db.schema import (
    model_usage_channels as channels,
)
from agent_server.infra.db.schema import (
    model_usage_display as display,
)
from agent_server.infra.db.schema import (
    model_usage_groups as groups,
)
from agent_server.infra.db.schema import (
    model_usage_prices as prices,
)
from agent_server.infra.db.schema import (
    model_usage_rates as rate_rows,
)
from agent_server.infra.db.schema import (
    model_usage_records as records,
)
from agent_server.infra.db.schema import (
    users,
)

_WRITE_BATCH = 250


class UsageAccountUnavailable(ValueError):
    """The owner has been removed or disabled."""


class UsageGroupUnavailable(ValueError):
    """A channel cannot be assigned to a missing or deleted group."""


async def _lock_account(conn: AsyncConnection, user_id: str) -> None:
    # Every usage write takes the same row lock. A first price and concurrent
    # ingestion therefore agree on which unpriced records need backfilling.
    disabled = (
        await conn.execute(
            select(users.c.disabled).where(users.c.id == user_id).with_for_update()
        )
    ).scalar_one_or_none()
    if disabled is None or disabled:
        raise UsageAccountUnavailable


def _price_version(row: Any) -> UsagePriceVersion:
    return UsagePriceVersion(
        id=row.id,
        effectiveAt=row.effective_at,
        rates=row.rates,
        peak=row.peak,
    )


async def _price_history(
    conn: AsyncConnection,
    user_id: str,
    models: set[str] | None = None,
) -> dict[str, list[UsagePriceVersion]]:
    query = (
        select(prices)
        .where(prices.c.user_id == user_id)
        .order_by(prices.c.effective_at)
    )
    if models is not None:
        if not models:
            return {}
        # Keep import queries under PostgreSQL's bind-parameter limit.
        query = query.where(
            prices.c.model
            == any_(bindparam("models", sorted(models), type_=ARRAY(Text)))
        )
    result: dict[str, list[UsagePriceVersion]] = defaultdict(list)
    for row in await conn.execute(query):
        result[row.model].append(_price_version(row))
    return result


async def _channel_settings(conn: AsyncConnection, user_id: str) -> dict[str, Any]:
    return {
        row.key: row
        for row in await conn.execute(
            select(channels).where(channels.c.user_id == user_id)
        )
    }


async def _group_settings(conn: AsyncConnection, user_id: str) -> dict[str, Any]:
    return {
        row.key: row
        for row in await conn.execute(select(groups).where(groups.c.user_id == user_id))
    }


class ModelUsageRepositoryMixin:
    _engine: AsyncEngine

    def _invalidate_reports(self) -> None:
        """Drop cached reports; every usage write changes at least one answer."""
        invalidate = getattr(self, 'invalidate_usage_report_cache', None)
        if invalidate is not None:
            invalidate()

    async def ingest_model_usage(
        self,
        user_id: str,
        facts: list[UsageRecord],
        *,
        historical: bool = False,
    ) -> int:
        if not facts:
            return 0
        async with closing_connection(self._engine, write=True) as conn:
            await _lock_account(conn, user_id)
            history = await _price_history(
                conn, user_id, {fact.model for fact in facts if fact.model is not None}
            )
            times = {
                model: [v.effectiveAt for v in versions]
                for model, versions in history.items()
            }
            known_channels = await _channel_settings(conn, user_id)
            known_groups = await _group_settings(conn, user_id)
            new_channels: dict[str, str | None] = {}
            new_groups: set[str] = set()
            inserted = 0
            batch = []
            for fact in facts:
                channel = known_channels.get(fact.channel)
                group_key = (
                    fact.group
                    if fact.group is not None
                    else channel.group_key
                    if channel
                    else None
                )
                group = known_groups.get(group_key)
                if any(
                    row and row.deleted_at and fact.at >= row.deleted_at
                    for row in (channel, group)
                ):
                    continue
                if fact.channel is not None and channel is None:
                    new_channels.setdefault(fact.channel, group_key)
                if group_key is not None and group is None:
                    new_groups.add(group_key)
                versions = history.get(fact.model, ())
                price = None
                if versions:
                    # The first configured rate owns earlier unpriced usage,
                    # including facts that arrive late after the initial fill.
                    index = max(0, bisect_right(times[fact.model], fact.at) - 1)
                    price = versions[-1 if historical else index]
                cost, period = (
                    record_charge(fact, price) if price is not None else (0, None)
                )
                batch.append(
                    {
                        "user_id": user_id,
                        "tool": fact.tool,
                        "origin": fact.origin,
                        "event_id": fact.id,
                        "occurred_at": fact.at,
                        "source_day": fact.at.astimezone(SOURCE_TIME_ZONE).date(),
                        "precision": fact.precision,
                        "model": fact.model,
                        "project": fact.project,
                        "session_id": fact.sessionId,
                        "session_key": usage_session_key(
                            fact.tool, fact.sessionId, fact.origin
                        ),
                        "turn_id": fact.turnId,
                        "channel": fact.channel,
                        "group_key": group_key,
                        "price_id": price.id if price is not None else None,
                        "price_period": period,
                        "cost_cny": cost,
                        **{
                            column: getattr(fact, attr)
                            for attr, column in COUNTS.items()
                        },
                    }
                )
                if len(batch) == _WRITE_BATCH:
                    inserted += await self._write_usage_batch(conn, batch)
                    batch.clear()
            if batch:
                inserted += await self._write_usage_batch(conn, batch)
            if new_groups:
                await conn.execute(
                    pg_insert(groups).on_conflict_do_nothing(),
                    [{"user_id": user_id, "key": key} for key in sorted(new_groups)],
                )
            if new_channels:
                await conn.execute(
                    pg_insert(channels).on_conflict_do_nothing(),
                    [
                        {"user_id": user_id, "key": key, "group_key": value}
                        for key, value in sorted(new_channels.items())
                    ],
                )
        self._invalidate_reports()
        return inserted

    @staticmethod

    async def _write_usage_batch(
        conn: AsyncConnection, batch: list[dict[str, Any]]
    ) -> int:
        accepted = await conn.execute(
            pg_insert(records)
            .values(batch)
            .on_conflict_do_nothing()
            .returning(records.c.event_id)
        )
        return len(accepted.all())

    async def save_model_usage_price(
        self, user_id: str, price: UsagePrice
    ) -> UsagePriceVersion:
        async with closing_connection(self._engine, write=True) as conn:
            await _lock_account(conn, user_id)
            previous = (await _price_history(conn, user_id, {price.model})).get(
                price.model, []
            )
            if previous and (previous[-1].rates, previous[-1].peak) == (
                price.rates,
                price.peak,
            ):
                return previous[-1]
            at = (await conn.execute(select(func.clock_timestamp()))).scalar_one()
            price_id = str(uuid4())
            payload = price.model_dump(mode="json")
            await conn.execute(
                insert(prices).values(
                    user_id=user_id,
                    id=price_id,
                    model=price.model,
                    effective_at=at,
                    rates=payload["rates"],
                    peak=payload["peak"],
                )
            )
            version = UsagePriceVersion(
                id=price_id, effectiveAt=at, rates=price.rates, peak=price.peak
            )
            if not previous:
                await self._fill_unpriced_usage(conn, user_id, price.model, version)
            self._invalidate_reports()
            return version

    @staticmethod

    async def _fill_unpriced_usage(
        conn: AsyncConnection,
        user_id: str,
        model: str,
        version: UsagePriceVersion,
    ) -> None:
        columns = (
            records.c.tool,
            records.c.origin,
            records.c.event_id,
            records.c.occurred_at,
            records.c.precision,
            records.c.input_tokens,
            records.c.output_tokens,
            records.c.cache_read_tokens,
            records.c.cache_write_tokens,
        )
        query = select(*columns).where(
            records.c.user_id == user_id,
            records.c.model == model,
            records.c.price_id.is_(None),
        )
        apply_price = (
            update(records)
            .where(
                records.c.user_id == user_id,
                records.c.tool == bindparam("fact_tool"),
                records.c.origin == bindparam("fact_origin"),
                records.c.event_id == bindparam("fact_id"),
            )
            .values(
                price_id=version.id,
                price_period=bindparam("period"),
                cost_cny=bindparam("charge"),
            )
        )
        async with conn.stream(query) as stream:
            async for rows in stream.partitions(_WRITE_BATCH):
                updates = []
                for row in rows:
                    fact = UsageRecord.model_construct(
                        at=row.occurred_at,
                        precision=row.precision,
                        inputTokens=row.input_tokens,
                        outputTokens=row.output_tokens,
                        cacheReadTokens=row.cache_read_tokens,
                        cacheWriteTokens=row.cache_write_tokens,
                    )
                    cost, period = record_charge(fact, version)
                    updates.append(
                        {
                            "fact_tool": row.tool,
                            "fact_origin": row.origin,
                            "fact_id": row.event_id,
                            "period": period,
                            "charge": cost,
                        }
                    )
                await conn.execute(apply_price, updates)

    async def get_model_usage_rate(self, source_day: str) -> Decimal | None:
        """Return the stored USD/CNY rate for a day, newest day at or before it."""
        async with read_connection(self._engine) as conn:
            return (
                await conn.execute(
                    select(rate_rows.c.usd_cny)
                    .where(rate_rows.c.source_day <= source_day)
                    .order_by(rate_rows.c.source_day.desc())
                    .limit(1)
                )
            ).scalar_one_or_none()

    async def save_model_usage_rate(
        self, source_day: str, usd_cny: Decimal, *, fetched_at: str
    ) -> bool:
        """Store a day's rate. Returns True when it was not already recorded."""
        async with closing_connection(self._engine, write=True) as conn:
            result = await conn.execute(
                pg_insert(rate_rows)
                .values(source_day=source_day, usd_cny=usd_cny, fetched_at=fetched_at)
                .on_conflict_do_nothing(index_elements=[rate_rows.c.source_day])
            )
            return result.rowcount > 0

    async def repricing_owners(self) -> list[str]:
        """Accounts that hold at least one unpriced-in-USD model version."""
        async with read_connection(self._engine) as conn:
            return list(
                (
                    await conn.execute(
                        select(records.c.user_id)
                        .where(records.c.model.is_not(None))
                        .distinct()
                    )
                ).scalars()
            )

    async def get_model_usage_display(
        self,
        user_id: str,
        *,
        connection: AsyncConnection | None = None,
    ) -> UsageDisplay:
        if connection is None:
            async with read_connection(self._engine) as conn:
                return await self.get_model_usage_display(user_id, connection=conn)
        data = (
            await connection.execute(
                select(display.c.settings).where(display.c.user_id == user_id)
            )
        ).scalar_one_or_none()
        return UsageDisplay.model_validate(data) if data is not None else UsageDisplay()

    async def list_model_usage_prices(
        self,
        user_id: str,
        *,
        connection: AsyncConnection | None = None,
    ) -> list[UsageModelPrice]:
        if connection is None:
            async with read_connection(self._engine) as conn:
                return await self.list_model_usage_prices(user_id, connection=conn)
        history = await _price_history(connection, user_id)
        for model in (
            await connection.execute(
                select(records.c.model)
                .where(
                    records.c.user_id == user_id,
                    records.c.model.is_not(None),
                )
                .distinct()
            )
        ).scalars():
            history.setdefault(model, [])
        return [
            UsageModelPrice(model=model, versions=versions[::-1])
            for model, versions in sorted(history.items())
        ]

    async def get_model_usage_settings(self, user_id: str) -> UsageSettings:
        async with read_connection(self._engine) as conn:
            channel_rows = (await _channel_settings(conn, user_id)).values()
            group_rows = (await _group_settings(conn, user_id)).values()
        return UsageSettings(
            prices=await self.list_model_usage_prices(user_id),
            display=await self.get_model_usage_display(user_id),
            channels=[
                UsageChannel(
                    key=r.key, group=r.group_key, deleted=r.deleted_at is not None
                )
                for r in sorted(channel_rows, key=lambda r: r.key)
            ],
            groups=[
                UsageGroup(key=r.key, deleted=r.deleted_at is not None)
                for r in sorted(group_rows, key=lambda r: r.key)
            ],
        )

    async def save_model_usage_display(
        self, user_id: str, value: UsageDisplay
    ) -> UsageDisplay:
        data = value.model_dump(mode="json")
        async with closing_connection(self._engine, write=True) as conn:
            await _lock_account(conn, user_id)
            await conn.execute(
                pg_insert(display)
                .values(user_id=user_id, settings=data)
                .on_conflict_do_update(
                    index_elements=[display.c.user_id],
                    set_={"settings": data},
                )
            )
        self._invalidate_reports()
        return value

    async def save_model_usage_group(
        self, user_id: str, value: UsageGroup
    ) -> UsageGroup:
        async with closing_connection(self._engine, write=True) as conn:
            await _lock_account(conn, user_id)
            deleted_at = func.clock_timestamp() if value.deleted else None
            upsert = pg_insert(groups).values(
                user_id=user_id, key=value.key, deleted_at=deleted_at
            )
            await conn.execute(
                upsert.on_conflict_do_update(
                    index_elements=[groups.c.user_id, groups.c.key],
                    set_={
                        "deleted_at": func.coalesce(groups.c.deleted_at, deleted_at)
                        if value.deleted
                        else None
                    },
                )
            )
        self._invalidate_reports()
        return value

    async def save_model_usage_channel(
        self, user_id: str, value: UsageChannel
    ) -> UsageChannel:
        async with closing_connection(self._engine, write=True) as conn:
            await _lock_account(conn, user_id)
            if value.group is not None and not value.deleted:
                group = (
                    await conn.execute(
                        select(groups.c.deleted_at).where(
                            groups.c.user_id == user_id,
                            groups.c.key == value.group,
                        )
                    )
                ).first()
                if group is None or group.deleted_at is not None:
                    raise UsageGroupUnavailable
            deleted_at = func.clock_timestamp() if value.deleted else None
            upsert = pg_insert(channels).values(
                user_id=user_id,
                key=value.key,
                group_key=value.group,
                deleted_at=deleted_at,
            )
            await conn.execute(
                upsert.on_conflict_do_update(
                    index_elements=[channels.c.user_id, channels.c.key],
                    set_={
                        "group_key": channels.c.group_key
                        if value.deleted
                        else value.group,
                        "deleted_at": func.coalesce(channels.c.deleted_at, deleted_at)
                        if value.deleted
                        else None,
                    },
                )
            )
            stored_group = (
                await conn.execute(
                    select(channels.c.group_key).where(
                        channels.c.user_id == user_id,
                        channels.c.key == value.key,
                    )
                )
            ).scalar_one()
        self._invalidate_reports()
        return UsageChannel(key=value.key, group=stored_group, deleted=value.deleted)
