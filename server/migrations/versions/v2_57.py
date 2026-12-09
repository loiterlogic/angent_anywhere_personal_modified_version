"""Make takeover the default for every session.

The clients no longer carry a takeover switch: a session that AA can drive is
driven. Sessions created before this migration used to start read-only and
waited for the switch, so their stored flag is set here as well. The column and
its server-side meaning are unchanged.

Revision ID: v2_57
Revises: v2_56
"""

import sqlalchemy as sa
from alembic import op

revision = "v2_57"
down_revision = "v2_56"
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.execute(sa.text("UPDATE sessions SET takeover = 1 WHERE takeover = 0"))


def downgrade() -> None:
    # The previous per-session values are not recoverable; leave them taken over.
    pass