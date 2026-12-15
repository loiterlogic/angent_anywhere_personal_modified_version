"""Tables for model usage and immutable price versions."""

from sqlalchemy import (
    BigInteger,
    Column,
    Date,
    DateTime,
    ForeignKey,
    Index,
    MetaData,
    Numeric,
    Table,
    Text,
)
from sqlalchemy.dialects.postgresql import JSONB

from agent_server.core.model_usage import COUNTS


def define_model_usage_rate_table(metadata: MetaData) -> Table:
    """The USD/CNY rate fetched each day, one row per source day."""
    return Table(
        "model_usage_rates",
        metadata,
        Column("source_day", Text, primary_key=True),
        Column("usd_cny", Numeric(20, 8), nullable=False),
        Column("fetched_at", Text, nullable=False),
    )


def define_model_usage_tables(
    metadata: MetaData,
) -> tuple[Table, Table, Table, Table, Table]:
    def account(*, primary_key: bool = False) -> Column:
        return Column(
            "user_id",
            Text,
            ForeignKey("users.id", ondelete="CASCADE"),
            nullable=False,
            primary_key=primary_key,
        )

    prices = Table(
        "model_usage_prices",
        metadata,
        Column("id", Text, primary_key=True),
        account(),
        Column("model", Text, nullable=False),
        Column("effective_at", DateTime(timezone=True), nullable=False),
        Column("rates", JSONB, nullable=False),
        Column("peak", JSONB(none_as_null=True)),
        Index(
            "idx_model_usage_price_model",
            "user_id",
            "model",
            "effective_at",
            unique=True,
        ),
    )
    records = Table(
        "model_usage_records",
        metadata,
        account(primary_key=True),
        Column("tool", Text, primary_key=True),
        Column("origin", Text, primary_key=True),
        Column("event_id", Text, primary_key=True),
        Column("occurred_at", DateTime(timezone=True), nullable=False),
        Column("source_day", Date, nullable=False),
        Column("precision", Text, nullable=False),
        Column("model", Text),
        Column("project", Text),
        Column("session_id", Text),
        Column("session_key", Text),
        Column("turn_id", Text),
        Column("channel", Text),
        Column("group_key", Text),
        *(Column(column, BigInteger) for column in COUNTS.values()),
        Column(
            "price_id", Text, ForeignKey("model_usage_prices.id", ondelete="CASCADE")
        ),
        Column("price_period", Text),
        Column("cost_cny", Numeric(38, 12), nullable=False, server_default="0"),
        Index("idx_model_usage_at", "user_id", "occurred_at"),
        Index("idx_model_usage_source_day", "user_id", "source_day"),
        Index(
            "idx_model_usage_session",
            "user_id",
            "tool",
            "session_key",
            "source_day",
            "origin",
        ),
        Index("idx_model_usage_model", "user_id", "model", "price_id"),
    )
    groups = Table(
        "model_usage_groups",
        metadata,
        account(primary_key=True),
        Column("key", Text, primary_key=True),
        Column("deleted_at", DateTime(timezone=True)),
    )
    channels = Table(
        "model_usage_channels",
        metadata,
        account(primary_key=True),
        Column("key", Text, primary_key=True),
        Column("group_key", Text),
        Column("deleted_at", DateTime(timezone=True)),
    )
    display = Table(
        "model_usage_display",
        metadata,
        account(primary_key=True),
        Column("settings", JSONB, nullable=False),
    )
    return prices, records, groups, channels, display
