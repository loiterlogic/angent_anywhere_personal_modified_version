"""Retire the takeover flag and the usage effort column; unarchive subagents.

Every session is controllable, so ``sessions.takeover`` no longer carries a
meaning, and a usage fact no longer records the thinking effort it was produced
with. A subagent conversation is never archived, so rows that were archived
before ``kind`` existed to tell them apart are reset here.

Revision ID: v2_64
Revises: v2_63
"""

import sqlalchemy as sa
from alembic import op

revision = "v2_64"
down_revision = "v2_63"
branch_labels = None
depends_on = None

_EFFORT_COLUMN = "effort"
_EFFORT_INDEX = "idx_model_usage_effort"
_TAKEOVER_COLUMN = "takeover"


def _columns(table: str) -> set[str]:
    return {
        str(column["name"])
        for column in sa.inspect(op.get_bind()).get_columns(table)
    }


def _index_names(table: str) -> set[str]:
    return {
        str(index["name"])
        for index in sa.inspect(op.get_bind()).get_indexes(table)
    }


def upgrade() -> None:
    # A database created from the current metadata and stamped at v2_63 has
    # neither column, so every drop is guarded by an existence check.
    if _EFFORT_INDEX in _index_names("model_usage_records"):
        op.drop_index(_EFFORT_INDEX, table_name="model_usage_records")
    if _EFFORT_COLUMN in _columns("model_usage_records"):
        op.drop_column("model_usage_records", _EFFORT_COLUMN)
    # A subagent conversation is reachable only through its parent and is never
    # archived, whatever an earlier release imported from its source.
    op.execute(
        "UPDATE sessions SET archived = 0, archived_at = NULL, "
        "dsh_archive_legacy = 0 WHERE kind = 'subagent' AND archived <> 0"
    )
    if _TAKEOVER_COLUMN in _columns("sessions"):
        op.drop_column("sessions", _TAKEOVER_COLUMN)


def downgrade() -> None:
    if _TAKEOVER_COLUMN not in _columns("sessions"):
        # v2_0 declared the column without a default and v2_57 made every row
        # taken over: fill existing rows with 1, then keep the original DDL.
        op.add_column(
            "sessions",
            sa.Column(
                _TAKEOVER_COLUMN,
                sa.Integer(),
                nullable=False,
                server_default="1",
            ),
        )
        op.alter_column("sessions", _TAKEOVER_COLUMN, server_default=None)
    if _EFFORT_COLUMN not in _columns("model_usage_records"):
        op.add_column("model_usage_records", sa.Column(_EFFORT_COLUMN, sa.Text()))
    if _EFFORT_INDEX not in _index_names("model_usage_records"):
        # The effort filter and ranking both read this column by account.
        op.create_index(
            _EFFORT_INDEX,
            "model_usage_records",
            ["user_id", _EFFORT_COLUMN],
            if_not_exists=True,
        )
