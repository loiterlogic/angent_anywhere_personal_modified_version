from __future__ import annotations

import json
import sqlite3
from collections.abc import Iterator

from connector.usage.record import Record

# Small logs are cheaper in memory. Large logs must not retain one Python
# record per call until the parser knows which legacy rows have a rich mirror.
_MEMORY_RECORDS = 256
Totals = tuple[int | None, ...]
Key = tuple[str, Totals]


class CodexMirrors:
    """Keep the parser's last-write/first-insertion ordering through spillover."""

    def __init__(self) -> None:
        self._rich: dict[Key, Record] = {}
        self._legacy: dict[str, tuple[Key, Record]] = {}
        self._db: sqlite3.Connection | None = None

    def close(self) -> None:
        if self._db is not None:
            self._db.close()

    def add(self, key: Key, record: Record, *, rich: bool) -> None:
        if self._db is None:
            if rich:
                self._rich[key] = record
            else:
                self._legacy[record["id"]] = (key, record)
            if len(self._rich) + len(self._legacy) > _MEMORY_RECORDS:
                self._spill()
        else:
            self._insert(key, record, rich=rich)

    def _spill(self) -> None:
        # SQLite creates a private, automatically removed temporary database
        # for the empty filename. Only already-normalized usage goes here.
        db = self._db = sqlite3.connect("")
        db.executescript("""
            PRAGMA cache_size = -1024;
            PRAGMA journal_mode = OFF;
            CREATE TABLE rich (mirror TEXT NOT NULL UNIQUE, payload TEXT NOT NULL);
            CREATE TABLE legacy (id TEXT NOT NULL UNIQUE, mirror TEXT NOT NULL, payload TEXT NOT NULL);
        """)
        for key, record in self._rich.items():
            self._insert(key, record, rich=True)
        for key, record in self._legacy.values():
            self._insert(key, record, rich=False)
        self._rich.clear()
        self._legacy.clear()

    def _insert(self, key: Key, record: Record, *, rich: bool) -> None:
        db = self._db
        assert db is not None
        mirror = json.dumps(key, separators=(",", ":"))
        payload = json.dumps(record, separators=(",", ":"))
        if rich:
            db.execute(
                """INSERT INTO rich VALUES (?, ?)
                          ON CONFLICT(mirror) DO UPDATE SET payload=excluded.payload""",
                (mirror, payload),
            )
        else:
            db.execute(
                """INSERT INTO legacy VALUES (?, ?, ?)
                          ON CONFLICT(id) DO UPDATE SET mirror=excluded.mirror, payload=excluded.payload""",
                (record["id"], mirror, payload),
            )

    def records(self) -> Iterator[Record]:
        if self._db is None:
            yield from self._rich.values()
            for key, record in self._legacy.values():
                if key not in self._rich:
                    yield record
            return
        for (payload,) in self._db.execute("SELECT payload FROM rich ORDER BY rowid"):
            yield json.loads(payload)
        for (payload,) in self._db.execute("""
            SELECT payload FROM legacy AS l
            WHERE NOT EXISTS (SELECT 1 FROM rich AS r WHERE r.mirror=l.mirror)
            ORDER BY l.rowid
        """):
            yield json.loads(payload)
