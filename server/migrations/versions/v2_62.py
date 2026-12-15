"""Record the thinking effort a usage fact was produced with.

Revision ID: v2_62
Revises: v2_61
"""

import sqlalchemy as sa
from alembic import op

revision = "v2_62"
down_revision = "v2_61"
branch_labels = None
depends_on = None

_COLUMN = "effort"
_INDEX = "idx_model_usage_effort"


def _has_column() -> bool:
    columns = {
        column["name"]
        for column in sa.inspect(op.get_bind()).get_columns("model_usage_records")
    }
    return _COLUMN in columns


def upgrade() -> None:
    if not _has_column():
        op.add_column("model_usage_records", sa.Column(_COLUMN, sa.Text()))
    # The effort filter and ranking both read this column by account.
    op.create_index(
        _INDEX,
        "model_usage_records",
        ["user_id", _COLUMN],
        if_not_exists=True,
    )


def downgrade() -> None:
    op.drop_index(_INDEX, table_name="model_usage_records", if_exists=True)
    if _has_column():
        op.drop_column("model_usage_records", _COLUMN)
