"""Historical usage parsing with synthetic data for each source format."""

import json
from datetime import UTC, date, datetime
from hashlib import sha256
from zoneinfo import ZoneInfo

import pytest
from agent_server.core.model_usage import usage_session_key
from agent_server.services.model_usage_import import parse_import

SHANGHAI = ZoneInfo("Asia/Shanghai")
SESSION_ID = "fixture-dsh-session"
SESSION_HASH = "09d0dd884322049556286aa171dfa6fd196d070934c0d9b7eb548c771e3bf8e6"
LEDGER_DAY_KEY = f"{2000 + 79}-{90 + 5}-{10 * 2}"


@pytest.fixture
def synthetic():
    return {
        "schema": "agents-anywhere/usage-baseline/v1",
        "totalTokens": 46,
        "days": [
            {
                "date": "2026-02-03",
                "rows": [
                    {"model": "example-a", "input": 20, "output": 4, "cached": 12, "calls": 3},
                    {"model": "example-b", "input": 8, "output": 2, "cached": 0, "calls": 1},
                ],
            },
        ],
    }


@pytest.fixture
def splitrail():
    return [
        "3.13.1",
        "Asia/Shanghai",
        {
            "projects": [{"id": "example", "paths": ["relative", "/work/example"]}],
            "rows": [
                {
                    "tool": "DeepSeek Harness",
                    "timestamp": 1770051600000,
                    "date": "2026-02-03",
                    "hour": 1,
                    "session": f"DeepSeek Harness:{SESSION_HASH}",
                    "model": "example-a",
                    "project": "example",
                    "inputTokens": 20,
                    "outputTokens": 8,
                    "cachedTokens": 7,
                    "reasoningTokens": 2,
                    "messages": 3,
                    "toolCalls": 4,
                    "filesRead": 5,
                    "filesEdited": 6,
                    "filesAdded": 2,
                    "terminalCommands": 1,
                    "cost": 99,
                },
            ],
        },
    ]


@pytest.fixture
def ledger():
    return {
        "days": {
            LEDGER_DAY_KEY: {
                "date": LEDGER_DAY_KEY,
                "at": "2026-12-10T01:15:00Z",
                "input": 31,
                "output": 12,
                "cacheRead": 8,
                "cacheWrite": 4,
                "reasoning": 2,
                "calls": 5,
                "cost": 99,
                "byProviderModel": {
                    "example-route:example-a": {
                        "input": 27,
                        "output": 10,
                        "cacheRead": 8,
                        "cacheWrite": 4,
                        "reasoning": 2,
                        "calls": 4,
                    },
                },
                "sessions": [
                    {
                        "id": SESSION_ID,
                        "at": "2026-12-10T01:15:00Z",
                        "project": "/work/example",
                        "input": 20,
                        "output": 8,
                        "cacheRead": 7,
                        "cacheWrite": 0,
                        "reasoning": 2,
                        "calls": 3,
                        "byProviderModel": {
                            "example-route:example-a": {
                                "input": 20,
                                "output": 8,
                                "cacheRead": 7,
                                "cacheWrite": 0,
                                "reasoning": 2,
                                "calls": 3,
                            },
                        },
                    },
                ],
            },
        },
    }


def test_synthetic_baseline_uses_local_day_and_has_no_session(synthetic):
    facts, notices = parse_import("synthetic", synthetic, SHANGHAI)

    assert notices == []
    assert [fact.model for fact in facts] == ["example-a", "example-b"]
    assert [
        (fact.inputTokens, fact.outputTokens, fact.cacheReadTokens, fact.calls)
        for fact in facts
    ] == [(20, 4, 12, 3), (8, 2, 0, 1)]
    for fact in facts:
        assert (fact.origin, fact.tool, fact.precision) == ("synthetic", "dsh", "day")
        assert fact.at == datetime(2026, 2, 2, 16, tzinfo=UTC)
        assert fact.sessionId is None
        assert fact.cacheWriteTokens is None


def test_splitrail_maps_counts_and_resolves_project(splitrail):
    facts, notices = parse_import("splitrail", splitrail, ZoneInfo("UTC"))

    (fact,) = facts
    (notice,) = notices
    assert "cached tokens together" in notice
    assert (fact.origin, fact.tool, fact.precision) == ("splitrail", "dsh", "bucket")
    assert fact.at == datetime(2026, 2, 2, 17, tzinfo=UTC)
    assert fact.sessionId == f"DeepSeek Harness:{SESSION_HASH}"
    assert fact.model == "example-a"
    assert fact.project == "/work/example"
    assert (fact.inputTokens, fact.outputTokens, fact.reasoningTokens) == (20, 8, 2)
    assert (fact.cacheReadTokens, fact.cacheWriteTokens) == (7, None)
    assert (fact.replies, fact.toolCalls, fact.calls) == (3, 4, None)
    assert (fact.fileReads, fact.fileEdits, fact.shellCommands) == (5, 8, 1)
    assert "cost" not in fact.model_dump()


def test_splitrail_recovers_invalid_date_from_epoch(splitrail):
    splitrail[2]["rows"][0]["date"] = LEDGER_DAY_KEY

    facts, notices = parse_import("splitrail", splitrail, SHANGHAI)

    (fact,) = facts
    assert fact.at == datetime(2026, 2, 2, 17, tzinfo=UTC)
    assert any("epoch timestamps for 1 rows" in notice for notice in notices)


def test_ledger_recovers_local_day_and_reconciles_totals(ledger):
    facts, notices = parse_import("dsh-ledger", ledger, SHANGHAI)

    session, model_remainder, day_remainder = facts
    assert any("recovered invalid day key" in notice and "2026-12-10" in notice for notice in notices)
    assert any("includes usage without a session" in notice for notice in notices)
    for fact in facts:
        assert (fact.origin, fact.tool, fact.precision) == ("ledger", "dsh", "day")
        assert fact.at.astimezone(SHANGHAI).date() == date(2026, 12, 10)
    assert session.at == datetime(2026, 12, 10, 1, 15, tzinfo=UTC)
    assert session.sessionId == SESSION_ID
    assert session.project == "/work/example"
    assert session.cacheWriteTokens == 0
    assert session.channel == model_remainder.channel == "example-route"
    assert session.model == model_remainder.model == "example-a"
    assert model_remainder.sessionId is day_remainder.sessionId is None
    assert model_remainder.at == day_remainder.at == datetime(2026, 12, 9, 16, tzinfo=UTC)
    assert (model_remainder.inputTokens, model_remainder.cacheWriteTokens) == (7, 4)
    assert day_remainder.channel is day_remainder.model is None
    assert (day_remainder.inputTokens, day_remainder.outputTokens, day_remainder.calls) == (4, 2, 1)
    assert {
        field: sum(getattr(fact, field) or 0 for fact in facts)
        for field in ("inputTokens", "outputTokens", "cacheReadTokens", "cacheWriteTokens", "reasoningTokens", "calls")
    } == {"inputTokens": 31, "outputTokens": 12, "cacheReadTokens": 8, "cacheWriteTokens": 4, "reasoningTokens": 2, "calls": 5}


@pytest.mark.parametrize(
    ("format", "fixture_name"),
    [("synthetic", "synthetic"), ("splitrail", "splitrail"), ("dsh-ledger", "ledger")],
)
def test_repeated_import_has_stable_unique_ids(format, fixture_name, request):
    document = request.getfixturevalue(fixture_name)
    facts, notices = parse_import(format, document, SHANGHAI)
    repeated, repeated_notices = parse_import(
        format, json.loads(json.dumps(document, sort_keys=True)), SHANGHAI
    )

    assert {fact.id: fact for fact in repeated} == {fact.id: fact for fact in facts}
    assert len({(fact.tool, fact.origin, fact.id) for fact in facts + repeated}) == len(facts)
    assert len(repeated) == len(facts)
    assert repeated_notices == notices


def test_splitrail_distinguishes_identical_rows_and_ignores_snapshot_price(splitrail):
    rows = splitrail[2]["rows"]
    rows.append({**rows[0], "cost": 10})
    facts, _ = parse_import("splitrail", splitrail, SHANGHAI)

    rows.reverse()
    rows[0]["cost"] = 100
    updated, _ = parse_import("splitrail", splitrail, SHANGHAI)
    assert len({fact.id for fact in facts}) == 2
    assert updated == facts


def test_dsh_native_ledger_and_splitrail_session_keys_match(ledger, splitrail):
    (splitrail_fact,), _ = parse_import("splitrail", splitrail, SHANGHAI)
    (ledger_fact, *_), _ = parse_import("dsh-ledger", ledger, SHANGHAI)

    assert usage_session_key("dsh", SESSION_ID, "native") == SESSION_HASH
    assert usage_session_key(ledger_fact.tool, ledger_fact.sessionId, ledger_fact.origin) == SESSION_HASH
    assert usage_session_key(splitrail_fact.tool, splitrail_fact.sessionId, splitrail_fact.origin) == SESSION_HASH
    assert usage_session_key("dsh", f"DeepSeek Harness:{SESSION_HASH.upper()}", "splitrail") == SESSION_HASH


@pytest.mark.parametrize(
    "label",
    [
        f"DeepSeek Harness:{SESSION_HASH[:-1]}",
        f"DeepSeek Harness:{SESSION_HASH[:-1]}g",
        f"Codex CLI:{SESSION_HASH}",
        f"deepseek harness:{SESSION_HASH}",
        SESSION_HASH,
    ],
)
def test_invalid_splitrail_hash_is_hashed_as_a_raw_session_id(label):
    assert usage_session_key("dsh", label, "splitrail") == sha256(label.encode()).hexdigest()


def test_prefixed_native_session_id_is_hashed_as_a_raw_id():
    label = f"DeepSeek Harness:{SESSION_HASH}"
    assert usage_session_key("dsh", label, "native") == sha256(label.encode()).hexdigest()


def test_ledger_invalid_key_date_uses_session_timestamp_local_day(ledger):
    facts, notices = parse_import("dsh-ledger", ledger, SHANGHAI)

    assert facts[0].at.astimezone(SHANGHAI).date() == date(2026, 12, 10)
    assert any("recovered invalid day key" in notice and "2026-12-10" in notice for notice in notices)


def test_ledger_rejects_totals_smaller_than_the_breakdown(ledger):
    ledger["days"][LEDGER_DAY_KEY]["input"] = 26

    with pytest.raises(ValueError, match="total for inputTokens is smaller than its breakdown"):
        parse_import("dsh-ledger", ledger, SHANGHAI)


def test_synthetic_rejects_nonmatching_total(synthetic):
    synthetic["totalTokens"] += 1

    with pytest.raises(ValueError, match="synthetic.totalTokens disagrees"):
        parse_import("synthetic", synthetic, SHANGHAI)


@pytest.mark.parametrize("count", [-1, True, "12", 10**15 + 1])
def test_splitrail_rejects_invalid_usage_counts(splitrail, count):
    splitrail[2]["rows"][0]["inputTokens"] = count

    with pytest.raises(ValueError, match=r"rows\[0\]\.inputTokens must be a non-negative integer"):
        parse_import("splitrail", splitrail, SHANGHAI)
