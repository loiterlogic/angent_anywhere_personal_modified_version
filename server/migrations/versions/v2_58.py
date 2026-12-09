"""Remove the model gateway and Tokens Anywhere link tables.

The model configuration, model channels and Tokens Anywhere link features are
gone. Their tables, the channel reconciliation tables those features added and
the two per-runtime columns that only served them are no longer read or written.

Every drop is guarded by ``sa.inspect`` so a database that never had some of
these tables (for example one restored from a partial dump) still migrates.

Revision ID: v2_58
Revises: v2_57
"""

import sqlalchemy as sa
from alembic import op

revision = "v2_58"
down_revision = "v2_57"
branch_labels = None
depends_on = None

# Children before parents: channel rows reference users and device runtimes,
# model assignments reference model profiles.
_TABLES = (
    "channel_rotation_intents",
    "channel_sync_outbox",
    "channel_device_gates",
    "channel_device_fences",
    "runtime_channel_sync",
    "runtime_admissions",
    "runtime_channel_switches",
    "runtime_channel_overrides",
    "model_channel_selections",
    "runtime_model_assignments",
    "model_profiles",
    "tokens_link_states",
    "tokens_links",
)

_COLUMNS = (
    ("device_runtimes", "model_connection_json"),
    ("device_runtimes", "managed_by"),
)


def upgrade() -> None:
    inspector = sa.inspect(op.get_bind())
    tables = set(inspector.get_table_names())
    for table in _TABLES:
        if table in tables:
            op.drop_table(table)
    for table, column in _COLUMNS:
        if table not in tables:
            continue
        columns = {item["name"] for item in inspector.get_columns(table)}
        if column in columns:
            op.drop_column(table, column)


def downgrade() -> None:
    # The dropped tables held user links, model profiles and in-flight channel
    # switches. Their shapes are still in the v2_50-v2_52 migrations, but the
    # rows cannot be restored, so a downgrade leaves the schema as it is.
    pass