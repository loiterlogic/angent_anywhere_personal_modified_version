from __future__ import annotations

import asyncio
from datetime import UTC, datetime, timedelta
from decimal import Decimal
from hashlib import sha256

from test_backend_mvp import make_client

from agent_server.core.auth import create_user_access_token
from agent_server.core.model_usage import UsageRecord


def test_model_usage_routes_repricing_idempotence_overlap_and_exports(tmp_path):
    client = make_client(tmp_path)
    store = client.app.state.store
    user_id = "usage-report-test"
    asyncio.run(store.create_user(user_id=user_id, password="secret", role="admin"))
    headers = {"Authorization": f"Bearer {create_user_access_token(user_id)}"}

    base_at = datetime(2026, 12, 9, 12, tzinfo=UTC)
    native = UsageRecord(
        id="native-event", tool="dsh", origin="native",
        at=base_at, precision="call",
        model="model-safe", project="/work/project", sessionId="session-native",
        turnId="turn-1", channel="provider", inputTokens=90,
        cacheReadTokens=10, outputTokens=20, calls=1,
    )
    splitrail = UsageRecord(
        id="splitrail-event", tool="dsh", origin="splitrail",
        at=base_at, precision="bucket",
        model="model-safe", project="/work/project", sessionId="DeepSeek Harness:" + sha256(b"session-native").hexdigest(),
        inputTokens=90, cacheReadTokens=40, outputTokens=20,
    )
    asyncio.run(store.ingest_model_usage(user_id, [native, splitrail]))
    assert asyncio.run(store.ingest_model_usage(user_id, [native, splitrail])) == 0

    first = client.put(
        "/api/v2/usage/price", headers=headers,
        json={"model": "model-safe", "rates": {"input": "1", "output": "2", "cacheRead": "3", "cacheWrite": "4"}},
    )
    assert first.status_code == 200, first.text
    assert Decimal(first.json()["rates"]["input"]) == Decimal(1)

    # This reporting workflow has exactly one effective native event; the Splitrail
    # duplicate is hidden and its combined cache amount cannot inflate hit rate.
    report = client.get("/api/v2/usage/report", headers=headers, params={"period": "all"})
    assert report.status_code == 200, report.text
    body = report.json()
    assert body["totals"]["calls"] == 1
    assert body["totals"]["costCny"] == "0.00016"
    assert body["cacheHitRate"] == 0.1

    session = client.get("/api/v2/usage/session", headers=headers, params={"tool": "dsh", "sessionId": "session-native"})
    assert session.status_code == 200, session.text
    assert session.json()["totals"]["costCny"] == "0.00016"
    assert len(session.json()["turns"]) == 1

    changed = client.put(
        "/api/v2/usage/price", headers=headers,
        json={"model": "model-safe", "rates": {"input": "10", "output": "20", "cacheRead": "30", "cacheWrite": "40"}},
    )
    assert changed.status_code == 200, changed.text
    # A change never rewrites history: the stored fact keeps its original rate.
    kept = client.get("/api/v2/usage/report", headers=headers, params={"period": "all"}).json()
    assert kept["totals"]["costCny"] == "0.00016"
    # A fact that occurs after the change is charged at the new rate.
    later = native.model_copy(update={
        "id": "native-event-2", "at": datetime.now(UTC) + timedelta(minutes=1), "turnId": "turn-2",
    })
    asyncio.run(store.ingest_model_usage(user_id, [later]))
    after = client.get("/api/v2/usage/report", headers=headers, params={"period": "all"}).json()
    assert after["totals"]["costCny"] == "0.00176"
    session_after = client.get(
        "/api/v2/usage/session", headers=headers, params={"tool": "dsh", "sessionId": "session-native"},
    ).json()
    assert len(session_after["turns"]) == 2

    for fmt in ("summary-csv", "calls-csv", "json"):
        response = client.get("/api/v2/usage/export", headers=headers, params={"period": "all", "timeZone": "UTC", "format": fmt})
        assert response.status_code == 200, response.text
        assert response.content
        if fmt == "json":
            assert response.json()["report"]["totals"]["calls"] == 2
            assert len(response.json()["records"]) == 2
    assert client.get("/api/v2/usage/report", params={"period": "today"}).status_code == 401


def test_report_cache_never_serves_a_stale_answer(tmp_path):
    """Every write drops the cache, so a cached read cannot hide new facts."""
    client = make_client(tmp_path)
    store = client.app.state.store
    user_id = "usage-cache-test"
    asyncio.run(store.create_user(user_id=user_id, password="secret", role="admin"))
    headers = {"Authorization": f"Bearer {create_user_access_token(user_id)}"}

    def total() -> str:
        body = client.get(
            "/api/v2/usage/report", headers=headers, params={"period": "all"}
        ).json()
        return body["totals"]["costCny"]

    fact = UsageRecord(
        id="cache-1", tool="dsh", origin="native",
        at=datetime(2026, 12, 9, 12, tzinfo=UTC), precision="call",
        model="cache-model", sessionId="cache-session", inputTokens=100, outputTokens=50, calls=1,
    )
    asyncio.run(store.ingest_model_usage(user_id, [fact]))
    client.put(
        "/api/v2/usage/price", headers=headers,
        json={"model": "cache-model", "rates": {"input": "10", "output": "20", "cacheRead": "0", "cacheWrite": "0"}},
    )
    first = total()
    assert first != "0"
    # A second identical read is served from the cache and must match.
    assert total() == first

    later = fact.model_copy(update={"id": "cache-2", "at": fact.at + timedelta(minutes=5)})
    asyncio.run(store.ingest_model_usage(user_id, [later]))
    # The write dropped the cache: the new fact must be visible immediately.
    assert total() != first


def test_report_periods_day_hours_and_day_only(tmp_path):
    client = make_client(tmp_path)
    store = client.app.state.store
    user_id = "usage-day-only-test"
    asyncio.run(store.create_user(user_id=user_id, password="secret", role="admin"))
    headers = {"Authorization": f"Bearer {create_user_access_token(user_id)}"}

    at = datetime.now(UTC) - timedelta(days=2)
    facts = [
        UsageRecord(
            id="call-a", tool="dsh", origin="native", at=at, precision="call",
            model="model-day", sessionId="session-a", inputTokens=1000, outputTokens=100, calls=1,
        ),
        UsageRecord(
            id="call-b", tool="dsh", origin="native", at=at + timedelta(hours=9), precision="call",
            model="model-day", sessionId="session-a", inputTokens=10, outputTokens=1, calls=1,
        ),
        UsageRecord(
            id="day-fact", tool="dsh", origin="native", at=at, precision="day",
            model="model-day", sessionId="session-day", inputTokens=50, outputTokens=5, calls=1,
        ),
    ]
    asyncio.run(store.ingest_model_usage(user_id, facts))

    report = client.get("/api/v2/usage/report", headers=headers, params={"period": "90d", "timeZone": "UTC"})
    assert report.status_code == 200, report.text
    body = report.json()
    assert body["fromDate"] == (datetime.now(UTC).date() - timedelta(days=89)).isoformat()
    assert "efforts" not in body["rankings"] and "efforts" not in body["options"]
    # Only call/bucket facts carry an hour; the day fact has its own per-day section.
    assert body["dayHours"]
    assert all(row["date"] and 0 <= row["hour"] <= 23 for row in body["dayHours"])
    assert sum(row["tokens"] for row in body["dayHours"]) == 1111
    assert [row["tokens"] for row in body["dayOnly"]] == [55]
    # Every day adds up: days == that day's dayHours + dayOnly.
    for day in body["days"]:
        hourly = sum(row["tokens"] for row in body["dayHours"] if row["date"] == day["date"])
        undated = sum(row["tokens"] for row in body["dayOnly"] if row["date"] == day["date"])
        assert day["tokens"] == hourly + undated

    exported = client.get(
        "/api/v2/usage/export", headers=headers,
        params={"period": "90d", "timeZone": "UTC", "format": "json"},
    )
    assert exported.status_code == 200, exported.text
    assert all("effort" not in record for record in exported.json()["records"])

    # A connector built before this release still sends `effort`: the batch is
    # accepted and the retired value is dropped instead of failing the upload.
    legacy = UsageRecord.model_validate({
        "id": "legacy-effort", "tool": "dsh", "origin": "native",
        "at": (at + timedelta(hours=3)).isoformat(), "precision": "call",
        "model": "model-day", "sessionId": "session-a", "effort": "high",
        "inputTokens": 7, "outputTokens": 1, "calls": 1,
    })
    assert not hasattr(legacy, "effort")
    asyncio.run(store.ingest_model_usage(user_id, [legacy]))
    again = client.get("/api/v2/usage/report", headers=headers, params={"period": "90d", "timeZone": "UTC"})
    assert again.json()["totals"]["tokens"] == 1111 + 55 + 8


def test_warm_usage_report_cache_serves_the_next_unfiltered_read(tmp_path):
    client = make_client(tmp_path)
    store = client.app.state.store
    user_id = "usage-warm-test"
    asyncio.run(store.create_user(user_id=user_id, password="secret", role="admin"))
    headers = {"Authorization": f"Bearer {create_user_access_token(user_id)}"}
    fact = UsageRecord(
        id="warm-1", tool="dsh", origin="native", at=datetime.now(UTC), precision="call",
        model="warm-model", sessionId="warm-session", inputTokens=5, outputTokens=1, calls=1,
    )
    asyncio.run(store.ingest_model_usage(user_id, [fact]))

    asyncio.run(store.warm_usage_report_cache(periods=("7d",)))

    # The warm entry is keyed on the resolved zone, so an explicit timeZone
    # equal to the display's zone reads the same cache entry.
    response = client.get("/api/v2/usage/report", headers=headers, params={"period": "7d", "timeZone": "Asia/Shanghai"})
    assert response.status_code == 200, response.text
    body = response.json()
    assert (user_id, "7d", body["timeZone"], None, None, ()) in store._usage_report_cache
    assert body["totals"]["tokens"] == 6