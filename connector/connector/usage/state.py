from __future__ import annotations

import json
import os
import sqlite3
from collections.abc import Iterator, Sequence
from contextlib import closing, contextmanager
from pathlib import Path
from threading import Event

from connector.core.config import ConnectorConfig
from connector.logging import logger
from connector.paths import connector_data_dir
from connector.usage.record import Record, stable_id
from connector.usage.source import READ_ERRORS, DesktopSources, Log

BATCH_SIZE = 250
_SCHEMA = """
    CREATE TABLE IF NOT EXISTS usage_files (
        source TEXT PRIMARY KEY,
        scanned TEXT,
        acknowledged TEXT
    );
    CREATE TABLE IF NOT EXISTS usage_records (
        tool TEXT NOT NULL,
        id TEXT NOT NULL,
        payload TEXT,
        PRIMARY KEY (tool, id)
    );
    CREATE INDEX IF NOT EXISTS pending_usage_records ON usage_records(tool, id) WHERE payload IS NOT NULL;
"""


class _ScanStopped(Exception):
    pass


class UsageState:
    """Keep normalized pending data until the server acknowledges it."""

    def __init__(self, path: Path) -> None:
        self.path = path

    @classmethod
    def for_connector(cls, config: ConnectorConfig) -> UsageState:
        scope = stable_id(config.server_url.rstrip("/"), config.connector_id)
        return cls(connector_data_dir() / "usage" / f"{scope}.sqlite3")

    @contextmanager
    def _connect(self) -> Iterator[sqlite3.Connection]:
        self.path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        # The queue contains workspaces and session identifiers, so create it owner-only.
        fd = os.open(self.path, os.O_CREAT | os.O_WRONLY, 0o600)
        os.close(fd)
        connection = sqlite3.connect(self.path, timeout=10)
        try:
            connection.executescript(_SCHEMA)
            with connection:
                yield connection
        finally:
            connection.close()

    def scan(self, sources: DesktopSources, stop_event: Event | None = None) -> None:
        if stop_event is not None and stop_event.is_set():
            return
        with self._connect() as db:
            staged = False
            for log in sources.logs():
                if stop_event is not None and stop_event.is_set():
                    break
                try:
                    fingerprint = log.fingerprint()
                    previous = db.execute(
                        "SELECT scanned FROM usage_files WHERE source = ?", (log.key,),
                    ).fetchone()
                    if previous is not None and fingerprint == previous[0]:
                        continue
                    # Queue rows and the file fingerprint in the same transaction.
                    # Stream inserts so a cold file need not fit in Python's heap.
                    with db:
                        self._stage(db, log, fingerprint, stop_event)
                    staged = True
                except _ScanStopped:
                    break
                except READ_ERRORS as exc:
                    logger.warning("usage source could not be read tool={} error_type={}", log.tool, type(exc).__name__)
            if staged:
                self._acknowledge_files(db)

    @staticmethod
    def _stage(
        db: sqlite3.Connection, log: Log, fingerprint: str, stop_event: Event | None,
    ) -> None:
        def rows() -> Iterator[tuple[str, str, str]]:
            with closing(log.load()) as records:
                for record in records:
                    if stop_event is not None and stop_event.is_set():
                        raise _ScanStopped
                    yield record["tool"], record["id"], json.dumps(record, separators=(",", ":"))

        db.executemany(
            "INSERT OR IGNORE INTO usage_records (tool, id, payload) VALUES (?, ?, ?)", rows(),
        )
        if stop_event is not None and stop_event.is_set():
            raise _ScanStopped
        try:
            unchanged = fingerprint == log.fingerprint()
        except FileNotFoundError:
            # A rolled/renamed file can disappear after a successful read. Keep
            # the observed rows, but leave the old path without a scan cursor.
            unchanged = False
        db.execute(
            """INSERT INTO usage_files (source, scanned) VALUES (?, ?)
               ON CONFLICT (source) DO UPDATE SET scanned = excluded.scanned""",
            (log.key, fingerprint if unchanged else None),
        )

    def batch(self) -> list[Record]:
        with self._connect() as db:
            return [json.loads(payload) for (payload,) in db.execute(
                "SELECT payload FROM usage_records WHERE payload IS NOT NULL ORDER BY tool, id LIMIT ?", (BATCH_SIZE,),
            )]

    def acknowledge(self, records: Sequence[Record]) -> None:
        with self._connect() as db:
            db.executemany(
                "UPDATE usage_records SET payload = NULL WHERE tool = ? AND id = ?",
                ((record["tool"], record["id"]) for record in records),
            )
            self._acknowledge_files(db)

    @staticmethod
    def _acknowledge_files(db: sqlite3.Connection) -> None:
        # A staged file snapshot is recoverable through the queue. Promote a scan cursor
        # only once all staged records have been acknowledged, including duplicate uploads.
        # Test the sparse pending index first; while a backlog exists, there is
        # no reason to enumerate the file table for each upload batch.
        if db.execute("SELECT 1 FROM usage_records WHERE payload IS NOT NULL LIMIT 1").fetchone() is None:
            db.execute("""
                UPDATE usage_files SET acknowledged = scanned
                WHERE scanned IS NOT acknowledged
                AND NOT EXISTS (SELECT 1 FROM usage_records WHERE payload IS NOT NULL)
            """)
