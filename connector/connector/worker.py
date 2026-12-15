"""Managed runtime worker for the Rust `aa-connector` binary.

The Rust connector owns the authenticated connector WebSocket. This process
contains the Python runtime adapters and local operations and speaks
newline-delimited JSON on stdin/stdout with the Rust side:

request   {"type":"request","id":"...","method":"runtime.call","params":{...}}
response  {"type":"response","id":"...","ok":true,"result":...}
ready     {"type":"ready","protocol":"aa-worker-v1","version":1}

Worker methods:
  ping           – liveness check
  runtime.call   – run one connector RPC method through the Python dispatcher
  sync.reconnect – tell event runtimes to resynchronize after a reconnect
  shutdown       – stop background tasks and exit

HTTP ingest, snapshots, attachment downloads and usage uploads are performed
by the Python `BackendRpcClient` HTTP paths with its own short-lived access
token, matching the pre-cutover behavior. Notifications from the dispatcher
are routed through its HTTP ingest queue because the worker holds no backend
WebSocket of its own.
"""

from __future__ import annotations

import asyncio
import json
import os
import sys
import threading
from pathlib import Path
from typing import Any

from connector.core.config import ConnectorConfig
from connector.logging import configure_connector_logging, logger
from connector.runtime_protocol.errors import RuntimeProtocolError
from connector.server.client import BackendRpcClient

WORKER_PROTOCOL = "aa-worker-v1"
WORKER_VERSION = 1


class WorkerClient(BackendRpcClient):
    """Route notifications through HTTP ingest: this process has no WebSocket."""

    async def send_notification(self, method: str, params: dict[str, Any]) -> None:
        await self.send_backend_notification(method, params)


def sync_state_path(config: ConnectorConfig) -> Path:
    """JSON sync-state file used by the Python runtime adapters.

    The plugin points `statePath` at the Rust connector's SQLite state store.
    The Python side must not open that file as JSON, so it keeps its own
    sibling document.
    """
    raw = config.state_path
    if raw:
        path = Path(raw).expanduser()
        if path.suffix.lower() in {".sqlite3", ".db", ".sqlite"}:
            return path.with_name(f"{config.connector_id}-sync-state.json")
        return path
    return Path(
        os.environ.get("AGENT_CONNECTOR_STATE_FILE")
        or Path(os.environ.get("AGENT_CONNECTOR_DATA_DIR", "~/.agents-anywhere")).expanduser()
        / "connector-state.json"
    )


class Worker:
    def __init__(self, config: ConnectorConfig) -> None:
        self.config = config
        from connector.server.sync_state import JsonSyncStateStore

        self.client = WorkerClient(
            config, sync_state_store=JsonSyncStateStore(sync_state_path(config))
        )
        self._tasks: list[asyncio.Task[Any]] = []
        self._write_lock = asyncio.Lock()
        self._closing = False
        self._sync_task: asyncio.Task[Any] | None = None
        self._hub: Any = None
        self._router_logs: Any = None

    async def start(self) -> None:
        client = self.client
        await client._egress.refresh()
        client._http_client = client._new_http_client(timeout=60)
        await self._start_local_router()
        # A worker without a Rust parent (debugging, tests) still publishes
        # runtime capabilities and syncs; the Rust side calls connect() for
        # normal operation so the two paths do not double-start.
        if os.environ.get("AA_CONNECTOR_WORKER_AUTOCONNECT", "0") == "1":
            await self.connect()
        self._tasks.append(asyncio.create_task(client._ingest.flush_loop()))
        self._tasks.append(asyncio.create_task(client._sync_state_flush_loop()))
        if os.environ.get("AGENT_CONNECTOR_USAGE_ENABLED", "1").strip().lower() in {
            "1",
            "true",
            "yes",
            "on",
        }:
            self._tasks.append(asyncio.create_task(client._usage_loop()))

    async def _start_local_router(self) -> None:
        """Serve the local MeshCall Router the DSH plugin's Bridge connects to.

        The plugin finds this worker through the DSH rendezvous file, so the
        Router and the DSH Sync service must be mounted before the runtime
        starts. Failures only disable DSH; Codex/Claude keep working.
        """
        from connector.mesh.hub import local_hub, set_local_hub
        from connector.mesh.logs import LogsService, open_log_hub

        try:
            hub = await local_hub()
            if self._hub is None:
                self._hub = hub
                set_local_hub(hub)
            # Only the services the DSH plugin calls are mounted. The Rust
            # connector owns the local control channel (aa.local.v2.Control).
            from connector.mesh.host import mount_host_services
            from connector.mesh.logs import LOGS_SERVICE  # noqa: F401

            logs = open_log_hub(
                Path(
                    os.environ.get(
                        "AA_CONNECTOR_LOG_DIR",
                        str(Path.home() / ".agents-anywhere" / "logs"),
                    )
                )
            )
            self._router_logs = logs
            await mount_host_services(hub, LogsService(logs))
        except Exception as exc:  # noqa: BLE001 - DSH is optional
            logger.warning(
                "local router unavailable; continuing without the DSH bridge error_type={} error={}",
                type(exc).__name__,
                exc,
            )

    async def connect(self) -> None:
        """Run once per backend connection, matching the pre-cutover client."""
        client = self.client
        request_session = client._dispatcher.new_session()
        self._tasks.append(
            asyncio.create_task(client._publish_runtime_capabilities(request_session))
        )
        await client._runtime_sync.reconnect_event_runtimes()
        if self._sync_task is None or self._sync_task.done():
            self._sync_task = asyncio.create_task(
                client._runtime_sync.sync_existing_loop()
            )
            self._tasks.append(self._sync_task)

    async def send_json(self, payload: dict[str, Any]) -> None:
        line = json.dumps(payload, ensure_ascii=False, allow_nan=False)
        async with self._write_lock:
            sys.stdout.write(line + "\n")
            sys.stdout.flush()

    async def dispatch(self, method: str, params: dict[str, Any]) -> Any:
        if method == "ping":
            return {"ok": True, "protocol": WORKER_PROTOCOL, "version": WORKER_VERSION}
        if method == "runtime.call":
            rpc_method = params.get("method")
            rpc_params = params.get("params") or {}
            if not isinstance(rpc_method, str) or not isinstance(rpc_params, dict):
                raise ValueError("method and params are required")
            return await self.client.dispatch(rpc_method, rpc_params)
        if method == "sync.reconnect":
            await self.connect()
            return {"reconnected": True}
        raise ValueError(f"unsupported worker method: {method}")

    async def shutdown(self) -> None:
        if self._closing:
            return
        self._closing = True
        for task in self._tasks:
            task.cancel()
        await asyncio.gather(*self._tasks, return_exceptions=True)
        self._tasks.clear()
        # Stop the runtimes before the local Router disappears, so their
        # final notifications still have a host to reach.
        for runtime_id in list(self.client.agent_runtime_supervisor.runtimes):
            try:
                await self.client.agent_runtime_supervisor.stop(runtime_id)
            except Exception:  # noqa: BLE001 - shutdown is bounded
                logger.exception("runtime stop failed runtime={}", runtime_id)
        if self._hub is not None:
            from connector.mesh.hub import set_local_hub

            await self._hub.stop()
            set_local_hub(None)
            self._hub = None
        if self._router_logs is not None:
            self._router_logs.close()
            self._router_logs = None
        client = self.client
        try:
            async with asyncio.timeout(2):
                await client._timeline_notifications.close()
                await client._ingest.post_batch([])
        except Exception:  # noqa: BLE001 - shutdown is bounded
            logger.warning("worker final notification flush incomplete")
        client._ingest.close()
        await client._timeline_notifications.abort()
        if client._http_client is not None:
            await client._http_client.aclose()
            client._http_client = None


async def run_worker(config: ConnectorConfig) -> None:
    worker = Worker(config)
    await worker.send_json(
        {"type": "ready", "protocol": WORKER_PROTOCOL, "version": WORKER_VERSION}
    )
    await worker.start()
    pending: dict[str, asyncio.Task[None]] = {}

    async def handle_request(message: dict[str, Any]) -> None:
        request_id = message.get("id")
        method = message.get("method")
        params = message.get("params") or {}
        if not isinstance(method, str) or not isinstance(params, dict):
            return
        try:
            result = await worker.dispatch(method, params)
            response = {"type": "response", "id": request_id, "ok": True, "result": result}
            await worker.send_json(response)
            if method == "shutdown":
                for task in list(pending.values()):
                    task.cancel()
        except RuntimeProtocolError as exc:
            await worker.send_json(
                {
                    "type": "response",
                    "id": request_id,
                    "ok": False,
                    "error": {"code": exc.code, "message": str(exc)},
                }
            )
        except Exception as exc:  # noqa: BLE001 - report the failure to Rust
            code = getattr(exc, "code", None) or exc.__class__.__name__
            await worker.send_json(
                {
                    "type": "response",
                    "id": request_id,
                    "ok": False,
                    "error": {"code": str(code), "message": str(exc)},
                }
            )

    loop = asyncio.get_running_loop()
    queue: asyncio.Queue[str | None] = asyncio.Queue()
    # Blocking stdin reads run on a dedicated thread so a closed stdin (and
    # process shutdown) is observed even while requests are in flight.
    def pump() -> None:
        while True:
            line = sys.stdin.readline()
            loop.call_soon_threadsafe(queue.put_nowait, line or None)
            if not line:
                return

    threading.Thread(target=pump, name="connector-worker-stdin", daemon=True).start()

    async def reader() -> None:
        while not worker._closing:
            line = await queue.get()
            if line is None:
                break
            try:
                message = json.loads(line)
            except ValueError:
                continue
            if message.get("type") != "request":
                continue
            key = str(message.get("id"))
            task = asyncio.create_task(handle_request(message))
            pending[key] = task
            task.add_done_callback(lambda done, key=key: pending.pop(key, None))
            if message.get("method") == "shutdown":
                break

    try:
        await reader()
    finally:
        await worker.shutdown()
        if pending:
            await asyncio.gather(*pending.values(), return_exceptions=True)


def main(argv: list[str] | None = None) -> None:
    import argparse

    parser = argparse.ArgumentParser(prog="connector-worker")
    parser.add_argument(
        "--config",
        default=os.environ.get("AGENT_CONNECTOR_CONFIG")
        or str(Path.home() / ".agents-anywhere" / "connector.json"),
    )
    args = parser.parse_args(argv)
    configure_connector_logging()
    config = ConnectorConfig.load(args.config)
    asyncio.run(run_worker(config))


if __name__ == "__main__":
    main()
