from __future__ import annotations

import io
import json
import os
import re
import sqlite3
import stat
import tarfile
from collections import Counter
from collections.abc import Callable, Iterator
from contextlib import contextmanager
from dataclasses import dataclass
from pathlib import Path, PurePosixPath
from typing import Any, BinaryIO

import zstandard

from connector.logging import logger
from connector.usage import antigravity, codex, dsh, raccoon
from connector.usage.record import Record, Tool

_DSH_LOG = re.compile(r"session(?:\.v([0-9]{1,3}))?\.jsonl(?:\.zstd|\.zst)?")
_MAX_ROW_BYTES = 32 * 1024 * 1024


@dataclass(frozen=True, slots=True)
class Log:
    tool: Tool
    path: Path
    parser: Callable[[BinaryIO], Iterator[Record]]
    metadata_revision: str = ""

    @property
    def key(self) -> str:
        return f"{self.tool}:{self.path}"

    def fingerprint(self) -> str:
        s = self.path.stat()
        return f"{s.st_dev}:{s.st_ino}:{s.st_size}:{s.st_mtime_ns}:{s.st_ctime_ns}:{self.metadata_revision}"

    def load(self) -> Iterator[Record]:
        with self.path.open("rb") as raw, _decompressed(raw, self.path.name) as log:
            yield from self.parser(log)


@dataclass(frozen=True, slots=True)
class DesktopSources:
    codex_home: Path
    antigravity_homes: tuple[Path, ...]
    dsh_home: Path
    raccoon_home: Path

    @classmethod
    def local(cls) -> DesktopSources:
        home = Path.home()
        gemini = home / ".gemini"
        return cls(
            Path(os.environ.get("CODEX_HOME") or home / ".codex").expanduser().absolute(),
            (gemini / "antigravity", gemini / "antigravity-cli"),
            Path(os.environ.get("DSH_HOME") or home / ".dsh").expanduser().absolute(),
            Path(
                os.environ.get("BOX_AGENT_HOME") or home / ".config" / "office-raccoon" / "agent"
            ).expanduser().absolute(),
        )

    def logs(self) -> Iterator[Log]:
        for folder in ("sessions", "archived_sessions"):
            for path in sorted((self.codex_home / folder).rglob("rollout-*")):
                if path.name.endswith((".jsonl", ".jsonl.zst", ".jsonl.zstd")) and _regular_file(path):
                    yield Log("codex", path, _codex)
        for root in self.antigravity_homes:
            yield from _antigravity_logs(root)
        dsh_logs: dict[Path, tuple[int, Path]] = {}
        for path in (self.dsh_home / "sessions").glob("*/*/session*.jsonl*"):
            match = _DSH_LOG.fullmatch(path.name)
            if match is None or not _regular_file(path):
                continue
            candidate = (int(match[1] or 0), path)
            previous = dsh_logs.get(path.parent)
            if previous is None or candidate > previous:
                dsh_logs[path.parent] = candidate
        for _, path in sorted(dsh_logs.values()):
            yield Log("dsh", path, _dsh)
        for path in sorted((self.dsh_home / "session-archive").glob("*.zst")):
            if _regular_file(path):
                yield Log("dsh", path, _archive)
        for path in sorted((self.raccoon_home / "sessions").glob("*/session.jsonl")):
            if _regular_file(path):
                yield Log("raccoon", path, _raccoon)


def _regular_file(path: Path) -> bool:
    try:
        return stat.S_ISREG(path.lstat().st_mode)
    except (FileNotFoundError, NotADirectoryError):
        return False


def _antigravity_logs(root: Path) -> Iterator[Log]:
    try:
        projects = antigravity.projects(root)
    except (OSError, sqlite3.Error):
        logger.warning("usage collection could not read Antigravity workspace metadata")
        projects = {}
    brain = root / "brain"
    transcripts: dict[str, Path] = {}
    for filename in ("transcript_full.jsonl", "transcript.jsonl"):
        for path in sorted(brain.glob(f"*/.system_generated/logs/{filename}")):
            session = antigravity.session_id(path.relative_to(brain).parts[0])
            if session is not None and _regular_file(path):
                transcripts[session] = path
    for session, path in transcripts.items():
        project = projects.get(session)

        def parse(stream: BinaryIO, session: str = session, project: str | None = project) -> Iterator[Record]:
            yield from antigravity.records(_json_rows(stream), session, project)

        yield Log("antigravity", path, parse, project or "")


@contextmanager
def _decompressed(raw: BinaryIO, name: str) -> Iterator[BinaryIO]:
    if name.endswith((".zst", ".zstd")):
        with (
            zstandard.ZstdDecompressor().stream_reader(
                raw, read_across_frames=True, closefd=False
            ) as stream,
            io.BufferedReader(stream) as buffered,
        ):
            yield buffered
    else:
        yield raw


def _json_rows(stream: BinaryIO) -> Iterator[dict[str, Any]]:
    while line := stream.readline(_MAX_ROW_BYTES + 1):
        if len(line) > _MAX_ROW_BYTES:
            while line and not line.endswith(b"\n"):
                line = stream.readline(_MAX_ROW_BYTES + 1)
            continue
        try:
            row = json.loads(line)
        except (UnicodeError, ValueError, RecursionError):
            # A writer can leave an incomplete last row. A size change triggers another read.
            continue
        if isinstance(row, dict):
            yield row


def _codex(stream: BinaryIO) -> Iterator[Record]:
    yield from codex.records(_json_rows(stream))


def _dsh(stream: BinaryIO) -> Iterator[Record]:
    yield from dsh.records(_json_rows(stream))


def _raccoon(stream: BinaryIO) -> Iterator[Record]:
    yield from raccoon.records(_json_rows(stream))


def _archive(stream: BinaryIO) -> Iterator[Record]:
    # Stream the archive in place. Members are never extracted or materialized on disk.
    with tarfile.open(fileobj=stream, mode="r|") as archive:
        for member in archive:
            path = PurePosixPath(member.name)
            if not member.isfile() or _DSH_LOG.fullmatch(path.name) is None:
                continue
            raw = archive.extractfile(member)
            if raw is not None:
                with raw, _decompressed(raw, path.name) as log:
                    yield from _dsh(log)


READ_ERRORS = (OSError, tarfile.TarError, zstandard.ZstdError)


def count_local(sources: DesktopSources) -> dict[str, Any]:
    records: dict[str, set[str]] = {
        "codex": set(), "antigravity": set(), "dsh": set(), "raccoon": set(),
    }
    sessions: dict[str, set[str]] = {key: set() for key in records}
    files: Counter[str] = Counter()
    errors: Counter[str] = Counter()
    for log in sources.logs():
        files[log.tool] += 1
        try:
            for record in log.load():
                records[log.tool].add(str(record["id"]))
                sessions[log.tool].add(str(record["sessionId"]))
        except READ_ERRORS:
            errors[log.tool] += 1
    return {tool: {"files": files[tool], "sessions": len(sessions[tool]), "records": len(identities),
                   "readErrors": errors[tool]} for tool, identities in records.items()}
