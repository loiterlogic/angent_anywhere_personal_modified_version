"""Add task metadata cards and their session links.

Revision ID: v2_61
Revises: v2_60
"""

from alembic import op
from sqlalchemy import MetaData

from agent_server.infra.db.task_schema import define_task_tables

revision = "v2_61"
down_revision = "v2_60"
branch_labels = None
depends_on = None


def _tables():
    metadata = MetaData()
    metadata.reflect(
        bind=op.get_bind(),
        only=["users", "connectors", "projects", "sessions"],
    )
    return define_task_tables(metadata)


def upgrade() -> None:
    for table in _tables():
        table.create(op.get_bind(), checkfirst=True)


def downgrade() -> None:
    # Tasks are client bookmarks; the previous server ignores these tables.
    return