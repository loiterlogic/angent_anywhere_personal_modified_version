"""Store the daily USD/CNY rate used to convert official list prices.

Revision ID: v2_60
Revises: v2_59
"""

from alembic import op
from sqlalchemy import Column, MetaData, Numeric, Table, Text

revision = "v2_60"
down_revision = "v2_59"
branch_labels = None
depends_on = None


def _table(metadata: MetaData) -> Table:
    return Table(
        "model_usage_rates",
        metadata,
        Column("source_day", Text, primary_key=True),
        Column("usd_cny", Numeric(20, 8), nullable=False),
        Column("fetched_at", Text, nullable=False),
    )


def upgrade() -> None:
    _table(MetaData()).create(op.get_bind(), checkfirst=True)


def downgrade() -> None:
    # Dropping the rate table only loses the conversion history; prices already
    # stored on facts stay as they were.
    return
