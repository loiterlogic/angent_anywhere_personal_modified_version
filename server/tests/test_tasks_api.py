from __future__ import annotations

import pytest
from fastapi import FastAPI
from fastapi.testclient import TestClient
from pydantic import ValidationError

from agent_server.api import tasks as tasks_api
from agent_server.core.models import (
    TaskCreateRequest,
    TaskListResponse,
    TaskPatchRequest,
    TaskResponse,
    TaskView,
)
from agent_server.deps import current_user_id, get_store

NOW = "2026-12-11T00:00:00Z"


def _task(**overrides) -> TaskView:
    values = {
        "id": "task_abc",
        "userId": "user",
        "connectorId": "device",
        "projectId": "proj",
        "projectName": "Repo",
        "deviceName": "Mac",
        "runtime": "codex",
        "runtimeId": "codex",
        "title": "Fix it",
        "prompt": "Fix the bug",
        "priority": "normal",
        "state": "open",
        "sessionIds": [],
        "createdAt": NOW,
        "updatedAt": NOW,
    }
    values.update(overrides)
    return TaskView(**values)


class FakeTaskStore:
    def __init__(self) -> None:
        self.task = _task()
        self.tasks = {self.task.id: self.task}
        self.error: Exception | None = None
        self.last_list: tuple[str, str | None] | None = None
        self.linked: tuple[str, str, str] | None = None
        self.deleted: str | None = None

    def _raise(self) -> None:
        if self.error is not None:
            raise self.error

    async def list_tasks(self, user_id: str, state: str | None = None):
        self._raise()
        self.last_list = (user_id, state)
        return [self.task]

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
        self._raise()
        task = _task(
            id="task_new",
            connectorId=connector_id,
            projectId=project_id,
            runtime=runtime,
            runtimeId=runtime_id or runtime,
            title=title,
            prompt=prompt,
            priority=priority,
        )
        self.tasks[task.id] = task
        return task

    async def get_task(self, task_id: str, user_id: str) -> TaskView:
        self._raise()
        try:
            return self.tasks[task_id]
        except KeyError:
            raise KeyError(task_id) from None

    async def update_task(
        self,
        task_id: str,
        user_id: str,
        title: str | None = None,
        priority: str | None = None,
        state: str | None = None,
    ) -> TaskView:
        self._raise()
        if task_id not in self.tasks:
            raise KeyError(task_id)
        updates = {
            key: value
            for key, value in (
                ("title", title),
                ("priority", priority),
                ("state", state),
            )
            if value is not None
        }
        self.tasks[task_id] = self.task.model_copy(
            update={**updates, "updatedAt": "2026-12-11T00:01:00Z"}
        )
        return self.tasks[task_id]

    async def delete_task(self, task_id: str, user_id: str) -> None:
        self._raise()
        if self.tasks.pop(task_id, None) is None:
            raise KeyError(task_id)
        self.deleted = task_id

    async def link_task_session(
        self,
        task_id: str,
        user_id: str,
        session_id: str,
    ) -> TaskView:
        self._raise()
        if task_id not in self.tasks:
            raise KeyError(task_id)
        self.linked = (task_id, user_id, session_id)
        return self.task.model_copy(update={"sessionIds": [session_id]})


def _client(store: FakeTaskStore) -> TestClient:
    app = FastAPI()
    app.include_router(tasks_api.router, prefix="/api/v2")
    app.dependency_overrides[current_user_id] = lambda: "user"
    app.dependency_overrides[get_store] = lambda: store
    return TestClient(app)


def test_task_routes_are_registered() -> None:
    router_routes = {
        (route.path, method)
        for route in tasks_api.router.routes
        for method in getattr(route, "methods", ())
    }
    assert ("/tasks", "GET") in router_routes
    assert ("/tasks", "POST") in router_routes
    assert ("/tasks/{task_id}", "GET") in router_routes
    assert ("/tasks/{task_id}", "PATCH") in router_routes
    assert ("/tasks/{task_id}", "DELETE") in router_routes
    assert ("/tasks/{task_id}/sessions", "POST") in router_routes

    app = FastAPI()
    app.include_router(tasks_api.router, prefix="/api/v2")
    paths = app.openapi()["paths"]
    assert set(paths) == {
        "/api/v2/tasks",
        "/api/v2/tasks/{task_id}",
        "/api/v2/tasks/{task_id}/sessions",
    }
    assert set(paths["/api/v2/tasks"]) == {"get", "post"}
    assert set(paths["/api/v2/tasks/{task_id}"]) == {"get", "patch", "delete"}


def test_task_view_defaults_and_serialization() -> None:
    view = TaskView(
        id="task_abc",
        userId="user",
        connectorId="device",
        projectId="proj",
        runtime="codex",
        runtimeId="codex",
        title="Fix it",
        prompt="Fix the bug",
        createdAt=NOW,
        updatedAt=NOW,
    )
    assert view.projectName == ""
    assert view.deviceName == ""
    assert view.priority == "normal"
    assert view.state == "open"
    assert view.sessionIds == []

    response = TaskResponse(task=view, serverTime=NOW).model_dump()
    assert response["task"]["id"] == "task_abc"
    assert response["task"]["sessionIds"] == []
    assert response["serverTime"] == NOW

    listed = TaskListResponse(tasks=[view], serverTime=NOW).model_dump()
    assert listed["tasks"][0]["projectName"] == ""


@pytest.mark.parametrize(
    "overrides",
    [
        {"priority": "low"},
        {"state": "closed"},
    ],
)
def test_task_view_rejects_values_outside_the_contract(overrides) -> None:
    with pytest.raises(ValidationError):
        _task(**overrides)


@pytest.mark.parametrize(
    "payload",
    [
        {},
        {"connectorId": "device", "projectId": "proj", "runtime": "codex"},
        {
            "connectorId": "device",
            "projectId": "proj",
            "runtime": "codex",
            "title": " ",
            "prompt": "Fix it",
        },
        {
            "connectorId": "device",
            "projectId": "proj",
            "runtime": "codex",
            "title": "Fix it",
            "prompt": "Fix it",
            "priority": "urgent",
        },
        {
            "connectorId": "device",
            "projectId": "proj",
            "runtime": "codex",
            "title": "Fix it",
            "prompt": "Fix it",
            "unknown": True,
        },
    ],
)
def test_task_create_request_validation(payload) -> None:
    with pytest.raises(ValidationError):
        TaskCreateRequest(**payload)


def test_task_create_request_strips_whitespace_and_defaults() -> None:
    request = TaskCreateRequest(
        connectorId=" device ",
        projectId=" proj ",
        runtime=" codex ",
        title="  Fix it  ",
        prompt="  Fix the bug  ",
    )
    assert request.connectorId == "device"
    assert request.projectId == "proj"
    assert request.runtime == "codex"
    assert request.runtimeId is None
    assert request.title == "Fix it"
    assert request.prompt == "Fix the bug"
    assert request.priority == "normal"


def test_task_patch_requires_at_least_one_field() -> None:
    with pytest.raises(ValidationError):
        TaskPatchRequest()
    assert TaskPatchRequest(state="done").state == "done"


def test_list_tasks_passes_the_state_filter() -> None:
    store = FakeTaskStore()
    response = _client(store).get("/api/v2/tasks", params={"state": "open"})
    assert response.status_code == 200
    assert response.json()["tasks"][0]["id"] == "task_abc"
    assert store.last_list == ("user", "open")


def test_list_tasks_rejects_unknown_state() -> None:
    store = FakeTaskStore()
    response = _client(store).get("/api/v2/tasks", params={"state": "closed"})
    assert response.status_code == 422
    assert store.last_list is None


def test_create_task_returns_the_task_response() -> None:
    store = FakeTaskStore()
    response = _client(store).post(
        "/api/v2/tasks",
        json={
            "connectorId": "device",
            "projectId": "proj",
            "runtime": "codex",
            "runtimeId": "codex-1",
            "title": " Fix it ",
            "prompt": " Fix the bug ",
        },
    )
    assert response.status_code == 200, response.text
    body = response.json()
    assert body["task"]["id"] == "task_new"
    assert body["task"]["runtimeId"] == "codex-1"
    assert body["task"]["title"] == "Fix it"
    assert body["serverTime"]


@pytest.mark.parametrize(
    ("error", "status_code"),
    [(KeyError("proj"), 404), (ValueError("bad"), 422)],
)
def test_create_task_maps_store_errors(error, status_code) -> None:
    store = FakeTaskStore()
    store.error = error
    response = _client(store).post(
        "/api/v2/tasks",
        json={
            "connectorId": "device",
            "projectId": "proj",
            "runtime": "codex",
            "title": "Fix it",
            "prompt": "Fix the bug",
        },
    )
    assert response.status_code == status_code


def test_patch_and_delete_task() -> None:
    store = FakeTaskStore()
    client = _client(store)
    patched = client.patch("/api/v2/tasks/task_abc", json={"state": "done"})
    assert patched.status_code == 200
    assert patched.json()["task"]["state"] == "done"

    deleted = client.delete("/api/v2/tasks/task_abc")
    assert deleted.status_code == 200
    assert deleted.json()["taskId"] == "task_abc"
    assert store.deleted == "task_abc"

    assert client.get("/api/v2/tasks/task_abc").status_code == 404


def test_link_task_session_returns_updated_task() -> None:
    store = FakeTaskStore()
    response = _client(store).post(
        "/api/v2/tasks/task_abc/sessions",
        json={"sessionId": "sess_1"},
    )
    assert response.status_code == 200, response.text
    assert response.json()["task"]["sessionIds"] == ["sess_1"]
    assert store.linked == ("task_abc", "user", "sess_1")