from __future__ import annotations

import secrets
from typing import Any

from sqlalchemy import delete, insert, select, update
from sqlalchemy.dialects.postgresql import insert as pg_insert

from agent_server.core.models import TaskView
from agent_server.core.utc import utc_now
from agent_server.infra.db.engine import read_connection
from agent_server.infra.repositories.store_support import (
    connectors_t,
    projects_t,
    sessions_t,
    task_sessions_t,
    tasks_t,
)

_TASK_PRIORITIES = frozenset({"normal", "high"})
_TASK_STATES = frozenset({"open", "done", "archived"})


def _task_select() -> Any:
    return (
        select(
            tasks_t,
            projects_t.c.name.label("project_name"),
            connectors_t.c.name.label("device_name"),
        )
        .select_from(
            tasks_t.join(
                projects_t,
                projects_t.c.id == tasks_t.c.project_id,
            ).join(
                connectors_t,
                connectors_t.c.id == tasks_t.c.connector_id,
            )
        )
    )


def _task_from_row(row: Any, session_ids: list[str]) -> TaskView:
    return TaskView(
        id=row["id"],
        userId=row["user_id"],
        connectorId=row["connector_id"],
        projectId=row["project_id"],
        projectName=row["project_name"],
        deviceName=row["device_name"],
        runtime=row["runtime"],
        runtimeId=row["runtime_id"],
        title=row["title"],
        prompt=row["prompt"],
        priority=row["priority"],
        state=row["state"],
        sessionIds=session_ids,
        createdAt=row["created_at"],
        updatedAt=row["updated_at"],
    )


def _clean_task_text(value: str, field: str, max_length: int) -> str:
    cleaned = value.strip()
    if not cleaned:
        raise ValueError(f"{field} must not be empty")
    if len(cleaned) > max_length:
        raise ValueError(f"{field} must be at most {max_length} characters")
    return cleaned


def _validate_priority(priority: str) -> str:
    if priority not in _TASK_PRIORITIES:
        raise ValueError("priority must be normal or high")
    return priority


def _validate_state(state: str) -> str:
    if state not in _TASK_STATES:
        raise ValueError("state must be open, done or archived")
    return state


async def _session_ids_by_task(
    conn: Any,
    task_ids: list[str],
) -> dict[str, list[str]]:
    """Aggregate linked sessions in link order, one query for the whole page."""
    session_ids: dict[str, list[str]] = {task_id: [] for task_id in task_ids}
    if not task_ids:
        return session_ids
    rows = (
        await conn.execute(
            select(task_sessions_t.c.task_id, task_sessions_t.c.session_id)
            .where(task_sessions_t.c.task_id.in_(task_ids))
            .order_by(
                task_sessions_t.c.created_at.asc(),
                task_sessions_t.c.session_id.asc(),
            )
        )
    ).all()
    for row in rows:
        session_ids.setdefault(str(row.task_id), []).append(str(row.session_id))
    return session_ids


class TaskRepositoryMixin:
    async def list_tasks(
        self,
        user_id: str,
        state: str | None = None,
    ) -> list[TaskView]:
        query = _task_select().where(tasks_t.c.user_id == user_id)
        if state is not None:
            query = query.where(tasks_t.c.state == _validate_state(state))
        query = query.order_by(tasks_t.c.updated_at.desc(), tasks_t.c.id.desc())
        async with read_connection(self._engine) as conn:
            rows = (await conn.execute(query)).mappings().all()
            session_ids = await _session_ids_by_task(
                conn, [str(row["id"]) for row in rows]
            )
        return [
            _task_from_row(row, session_ids.get(str(row["id"]), []))
            for row in rows
        ]

    async def get_task(self, task_id: str, user_id: str) -> TaskView:
        query = _task_select().where(
            tasks_t.c.id == task_id,
            tasks_t.c.user_id == user_id,
        )
        async with read_connection(self._engine) as conn:
            row = (await conn.execute(query)).mappings().first()
            if row is None:
                raise KeyError(task_id)
            session_ids = await _session_ids_by_task(conn, [str(row["id"])])
        return _task_from_row(row, session_ids.get(task_id, []))

    async def create_task(
        self,
        user_id: str,
        connector_id: str,
        project_id: str,
        runtime: str,
        runtime_id: str | None,
        title: str,
        prompt: str,
        priority: str,
    ) -> TaskView:
        cleaned_title = _clean_task_text(title, "title", 200)
        cleaned_prompt = _clean_task_text(prompt, "prompt", 20000)
        cleaned_runtime = _clean_task_text(runtime, "runtime", 100)
        # ``runtime_id`` is optional for newer clients: a runtime that has only
        # the legacy single instance is addressed by its runtime name.
        cleaned_runtime_id = _clean_task_text(
            runtime_id or cleaned_runtime,
            "runtimeId",
            100,
        )
        cleaned_priority = _validate_priority(priority)
        task_id = f"task_{secrets.token_urlsafe(10)}"
        now = utc_now()
        async with self._engine.begin() as conn:
            connector = (
                await conn.execute(
                    select(connectors_t.c.id).where(
                        connectors_t.c.id == connector_id,
                        connectors_t.c.user_id == user_id,
                        connectors_t.c.revoked == 0,
                    )
                )
            ).first()
            if connector is None:
                raise KeyError(connector_id)
            project = (
                await conn.execute(
                    select(projects_t.c.id).where(
                        projects_t.c.id == project_id,
                        projects_t.c.user_id == user_id,
                        projects_t.c.connector_id == connector_id,
                    )
                )
            ).first()
            if project is None:
                raise KeyError(project_id)
            await conn.execute(
                insert(tasks_t).values(
                    id=task_id,
                    user_id=user_id,
                    connector_id=connector_id,
                    project_id=project_id,
                    runtime=cleaned_runtime,
                    runtime_id=cleaned_runtime_id,
                    title=cleaned_title,
                    prompt=cleaned_prompt,
                    priority=cleaned_priority,
                    state="open",
                    created_at=now,
                    updated_at=now,
                )
            )
        return await self.get_task(task_id, user_id)

    async def update_task(
        self,
        task_id: str,
        user_id: str,
        title: str | None = None,
        priority: str | None = None,
        state: str | None = None,
    ) -> TaskView:
        values: dict[str, Any] = {}
        if title is not None:
            values["title"] = _clean_task_text(title, "title", 200)
        if priority is not None:
            values["priority"] = _validate_priority(priority)
        if state is not None:
            values["state"] = _validate_state(state)
        if not values:
            return await self.get_task(task_id, user_id)
        values["updated_at"] = utc_now()
        async with self._engine.begin() as conn:
            result = await conn.execute(
                update(tasks_t)
                .where(
                    tasks_t.c.id == task_id,
                    tasks_t.c.user_id == user_id,
                )
                .values(**values)
            )
        if result.rowcount == 0:
            raise KeyError(task_id)
        return await self.get_task(task_id, user_id)

    async def delete_task(self, task_id: str, user_id: str) -> None:
        async with self._engine.begin() as conn:
            owned = (
                await conn.execute(
                    select(tasks_t.c.id).where(
                        tasks_t.c.id == task_id,
                        tasks_t.c.user_id == user_id,
                    )
                )
            ).first()
            if owned is None:
                raise KeyError(task_id)
            await conn.execute(
                delete(tasks_t).where(
                    tasks_t.c.id == task_id,
                    tasks_t.c.user_id == user_id,
                )
            )

    async def link_task_session(
        self,
        task_id: str,
        user_id: str,
        session_id: str,
    ) -> TaskView:
        async with self._engine.begin() as conn:
            task = (
                await conn.execute(
                    select(tasks_t.c.id, tasks_t.c.connector_id).where(
                        tasks_t.c.id == task_id,
                        tasks_t.c.user_id == user_id,
                    )
                )
            ).first()
            if task is None:
                raise KeyError(task_id)
            session = (
                await conn.execute(
                    select(sessions_t.c.id, sessions_t.c.connector_id)
                    .select_from(
                        sessions_t.join(
                            connectors_t,
                            connectors_t.c.id == sessions_t.c.connector_id,
                        )
                    )
                    .where(
                        sessions_t.c.id == session_id,
                        connectors_t.c.user_id == user_id,
                    )
                )
            ).first()
            if session is None:
                raise KeyError(session_id)
            if session.connector_id != task.connector_id:
                raise ValueError("session belongs to a different device")
            # Linking is idempotent: a client may retry after a lost response.
            await conn.execute(
                pg_insert(task_sessions_t)
                .values(
                    task_id=task_id,
                    session_id=session_id,
                    created_at=utc_now(),
                )
                .on_conflict_do_nothing()
            )
        return await self.get_task(task_id, user_id)

    async def unlink_task_session(
        self,
        task_id: str,
        user_id: str,
        session_id: str,
    ) -> TaskView:
        async with self._engine.begin() as conn:
            owned = (
                await conn.execute(
                    select(tasks_t.c.id).where(
                        tasks_t.c.id == task_id,
                        tasks_t.c.user_id == user_id,
                    )
                )
            ).first()
            if owned is None:
                raise KeyError(task_id)
            await conn.execute(
                delete(task_sessions_t).where(
                    task_sessions_t.c.task_id == task_id,
                    task_sessions_t.c.session_id == session_id,
                )
            )
        return await self.get_task(task_id, user_id)