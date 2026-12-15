from __future__ import annotations

from typing import Annotated, Literal

from fastapi import APIRouter, Depends, HTTPException, Query

from agent_server.core.models import (
    TaskCreateRequest,
    TaskDeleteResponse,
    TaskLinkSessionRequest,
    TaskListResponse,
    TaskPatchRequest,
    TaskResponse,
)
from agent_server.core.utc import utc_now
from agent_server.deps import current_user_id, get_store
from agent_server.infra.repositories.facade import Store

router = APIRouter(prefix="/tasks", tags=["tasks"])

TaskState = Literal["open", "done", "archived"]

UserIdDep = Annotated[str, Depends(current_user_id)]
StoreDep = Annotated[Store, Depends(get_store)]


@router.get("", response_model=TaskListResponse)
async def list_tasks(
    user_id: UserIdDep,
    store: StoreDep,
    state: Annotated[TaskState | None, Query()] = None,
) -> TaskListResponse:
    return TaskListResponse(
        tasks=await store.list_tasks(user_id, state=state),
        serverTime=utc_now(),
    )


@router.post("", response_model=TaskResponse)
async def create_task(
    payload: TaskCreateRequest,
    user_id: UserIdDep,
    store: StoreDep,
) -> TaskResponse:
    try:
        task = await store.create_task(
            user_id,
            payload.connectorId,
            payload.projectId,
            payload.runtime,
            payload.runtimeId,
            payload.title,
            payload.prompt,
            payload.priority,
        )
    except KeyError:
        raise HTTPException(
            status_code=404,
            detail="connector or project not found",
        ) from None
    except ValueError as exc:
        raise HTTPException(status_code=422, detail=str(exc)) from exc
    return TaskResponse(task=task, serverTime=utc_now())


@router.get("/{task_id}", response_model=TaskResponse)
async def get_task(
    task_id: str,
    user_id: UserIdDep,
    store: StoreDep,
) -> TaskResponse:
    try:
        task = await store.get_task(task_id, user_id)
    except KeyError:
        raise HTTPException(status_code=404, detail="task not found") from None
    return TaskResponse(task=task, serverTime=utc_now())


@router.patch("/{task_id}", response_model=TaskResponse)
async def patch_task(
    task_id: str,
    payload: TaskPatchRequest,
    user_id: UserIdDep,
    store: StoreDep,
) -> TaskResponse:
    try:
        task = await store.update_task(
            task_id,
            user_id,
            title=payload.title,
            priority=payload.priority,
            state=payload.state,
        )
    except KeyError:
        raise HTTPException(status_code=404, detail="task not found") from None
    except ValueError as exc:
        raise HTTPException(status_code=422, detail=str(exc)) from exc
    return TaskResponse(task=task, serverTime=utc_now())


@router.delete("/{task_id}", response_model=TaskDeleteResponse)
async def delete_task(
    task_id: str,
    user_id: UserIdDep,
    store: StoreDep,
) -> TaskDeleteResponse:
    try:
        await store.delete_task(task_id, user_id)
    except KeyError:
        raise HTTPException(status_code=404, detail="task not found") from None
    return TaskDeleteResponse(taskId=task_id, serverTime=utc_now())


@router.post("/{task_id}/sessions", response_model=TaskResponse)
async def link_task_session(
    task_id: str,
    payload: TaskLinkSessionRequest,
    user_id: UserIdDep,
    store: StoreDep,
) -> TaskResponse:
    try:
        task = await store.link_task_session(
            task_id,
            user_id,
            payload.sessionId,
        )
    except KeyError:
        raise HTTPException(
            status_code=404,
            detail="task or session not found",
        ) from None
    except ValueError as exc:
        raise HTTPException(status_code=422, detail=str(exc)) from exc
    return TaskResponse(task=task, serverTime=utc_now())