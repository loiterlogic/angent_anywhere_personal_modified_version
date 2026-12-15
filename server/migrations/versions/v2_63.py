"""Mark subagent conversations and link them to their parent session.

Revision ID: v2_63
Revises: v2_62
"""

import sqlalchemy as sa
from alembic import op

revision = "v2_63"
down_revision = "v2_62"
branch_labels = None
depends_on = None


def _columns() -> set[str]:
    return {
        str(column["name"])
        for column in sa.inspect(op.get_bind()).get_columns("sessions")
    }


_INDEX = "idx_sessions_connector_runtime_external"


def upgrade() -> None:
    columns = _columns()
    if "kind" not in columns:
        op.add_column(
            "sessions",
            sa.Column("kind", sa.Text(), nullable=False, server_default="chat"),
        )
    if "parent_external_session_id" not in columns:
        op.add_column(
            "sessions", sa.Column("parent_external_session_id", sa.Text())
        )
    # Rows observed as subagents before this column existed must leave every
    # session list at once, not only when their connector next reports them.
    op.execute(
        "UPDATE sessions SET kind = 'subagent' "
        "WHERE source_state_reason = 'subagent' AND kind <> 'subagent'"
    )
    # Parent resolution and native-id lookups must not scan a connector's rows.
    op.create_index(
        _INDEX,
        "sessions",
        ["connector_id", "runtime_id", "external_session_id"],
        unique=False,
        if_not_exists=True,
        postgresql_where=sa.text("external_session_id IS NOT NULL"),
    )


def downgrade() -> None:
    op.drop_index(_INDEX, table_name="sessions", if_exists=True)
    columns = _columns()
    if "parent_external_session_id" in columns:
        op.drop_column("sessions", "parent_external_session_id")
    if "kind" in columns:
        op.drop_column("sessions", "kind")
