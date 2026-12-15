"""Task metadata cards shown on mobile clients.

A task is only a bookmark for work the user wants to do; it never changes the
Runtime/Connector protocol and the server never creates a session for it. The
client creates the session through the existing session endpoints and links it
to the task afterwards.
"""

from sqlalchemy import (
    CheckConstraint,
    Column,
    ForeignKey,
    Index,
    MetaData,
    PrimaryKeyConstraint,
    Table,
    Text,
)


def define_task_tables(metadata: MetaData) -> tuple[Table, Table]:
    tasks = Table(
        "tasks",
        metadata,
        Column("id", Text, primary_key=True),
        Column(
            "user_id",
            Text,
            ForeignKey("users.id", ondelete="CASCADE"),
            nullable=False,
        ),
        Column(
            "connector_id",
            Text,
            ForeignKey("connectors.id", ondelete="CASCADE"),
            nullable=False,
        ),
        Column(
            "project_id",
            Text,
            ForeignKey("projects.id", ondelete="CASCADE"),
            nullable=False,
        ),
        Column("runtime", Text, nullable=False),
        Column("runtime_id", Text, nullable=False),
        Column("title", Text, nullable=False),
        Column("prompt", Text, nullable=False),
        Column("priority", Text, nullable=False, server_default="normal"),
        Column("state", Text, nullable=False, server_default="open"),
        Column("created_at", Text, nullable=False),
        Column("updated_at", Text, nullable=False),
        CheckConstraint(
            "priority IN ('normal','high')",
            name="ck_tasks_priority",
        ),
        CheckConstraint(
            "state IN ('open','done','archived')",
            name="ck_tasks_state",
        ),
        Index("idx_tasks_user_state_updated", "user_id", "state", "updated_at"),
    )
    task_sessions = Table(
        "task_sessions",
        metadata,
        Column(
            "task_id",
            Text,
            ForeignKey("tasks.id", ondelete="CASCADE"),
            nullable=False,
        ),
        Column(
            "session_id",
            Text,
            ForeignKey("sessions.id", ondelete="CASCADE"),
            nullable=False,
        ),
        Column("created_at", Text, nullable=False),
        PrimaryKeyConstraint("task_id", "session_id"),
        Index("idx_task_sessions_session", "session_id"),
    )
    return tasks, task_sessions