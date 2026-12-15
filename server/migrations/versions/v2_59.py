"""Add durable model usage, price history and display preferences.

Revision ID: v2_59
Revises: v2_58
"""

from alembic import op
from sqlalchemy import MetaData

from agent_server.infra.db.model_usage_schema import define_model_usage_tables

revision = "v2_59"
down_revision = "v2_58"
branch_labels = None
depends_on = None


def _tables():
    metadata = MetaData()
    metadata.reflect(bind=op.get_bind(), only=["users"])
    return define_model_usage_tables(metadata)


def upgrade() -> None:
    for table in _tables():
        table.create(op.get_bind(), checkfirst=True)


def downgrade() -> None:
    # The previous server ignores these tables. Retain imported facts and price history.
    return
