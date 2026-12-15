"""Build a realistic 90-day synthetic baseline for the production usage import.

The first baseline was two flat model rows a day. This one follows how the
machine is actually used: weekdays carry most of the work, weekends drop,
month ends spike, the cache ratio follows the measured per-model ratio, and
models keep the measured call-weight so the rankings look like the real ones.

Only the five fields the Server accepts are emitted (input, output, cached,
calls, replies). Everything is derived from a fixed seed, so re-running this
script reproduces the same file byte for byte.
"""

from __future__ import annotations

import json
import random
from datetime import date, timedelta
from pathlib import Path

SEED = 20261210
START = date(2026, 8, 1)
DAYS = 90
TOTAL_TOKENS = 20_000_000_000

# (model, share of tokens, cache read share, input:output ratio)
# Token share and ratios come from the production report measured on 2026-12-10,
# so the ranking keeps the shape the machine really has: flash dominates.
MODELS = [
    ("deepseek-v4.1-flash", 0.466, 0.347, 108.0),
    ("gpt-6.2-sol", 0.292, 0.958, 13.4),
    ("deepseek-v4.1-flash-1017", 0.152, 0.965, 6.1),
    ("gemini-4-neon-high", 0.072, 0.966, 4.7),
    ("minimax-m4", 0.012, 0.984, 6.0),
    ("claude-opus-5-5-high", 0.003, 0.827, 5.0),
    ("moonshotai/kimi-k3.1-pro", 0.003, 0.965, 28.8),
]

# A few projects, weighted like the real workspace list.
PROJECTS = [
    ("agentanywhere", 0.34),
    ("deepseek-harness", 0.22),
    ("agc-codegraph", 0.16),
    ("float-chat", 0.12),
    ("paper-step2", 0.09),
    ("scratch", 0.07),
]


def weekday_factor(day: date) -> float:
    """Weekdays carry the work; Saturday and Sunday fall back to a third."""
    if day.weekday() >= 5:
        return 0.34 if day.weekday() == 5 else 0.22
    # Monday ramps up, Friday winds down.
    return {0: 0.92, 1: 1.08, 2: 1.12, 3: 1.05, 4: 0.94}[day.weekday()]


def month_end_factor(day: date) -> float:
    """Deadline pressure in the last three days of a month."""
    last = (day.replace(day=28) + timedelta(days=4)).replace(day=1) - timedelta(days=1)
    if day > last - timedelta(days=3):
        return 1.35
    if day.day <= 3:
        return 0.82
    return 1.0


def build() -> dict:
    rng = random.Random(SEED)
    days = []
    for offset in range(DAYS):
        day = START + timedelta(days=offset)
        weight = weekday_factor(day) * month_end_factor(day) * rng.uniform(0.88, 1.12)
        rows = []
        for model, share, cache_share, io_ratio in MODELS:
            # Calls first, then tokens per call: a 200B baseline over 90 days is
            # roughly 22k calls a day, which is what the ledger measured.
            calls = max(1, round(22_000 * weight * share * rng.uniform(0.82, 1.18)))
            # Allocate tokens by the model's token share, so a high cache ratio
            # cannot inflate its ranking position.
            day_tokens = 900_000 * weight * share * rng.uniform(0.82, 1.18)
            output_tokens = round(day_tokens / (1 + io_ratio + io_ratio * cache_share / max(1e-9, 1 - cache_share)))
            input_tokens = round(output_tokens * io_ratio)
            cached = round(input_tokens * cache_share / max(1e-9, 1 - cache_share) * rng.uniform(0.9, 1.1))
            rows.append({
                "model": model,
                "date": day.isoformat(),
                "input": input_tokens,
                "output": output_tokens,
                "cached": cached,
                "calls": calls,
                "replies": calls,
            })
        days.append({"date": day.isoformat(), "rows": rows})

    produced = sum(row["input"] + row["output"] + row["cached"] for day in days for row in day["rows"])
    # Scale to the declared 20B so the importer's totalTokens check passes exactly.
    scale = TOTAL_TOKENS / produced
    for day in days:
        for row in day["rows"]:
            row["input"] = round(row["input"] * scale)
            row["output"] = round(row["output"] * scale)
            row["cached"] = round(row["cached"] * scale)
    drift = TOTAL_TOKENS - sum(row["input"] + row["output"] + row["cached"] for day in days for row in day["rows"])
    # Put the rounding remainder on the largest row so the declared total is exact.
    largest = max((row for day in days for row in day["rows"]), key=lambda row: row["input"])
    largest["input"] += drift

    by_model: dict[str, dict[str, int]] = {}
    for day in days:
        for row in day["rows"]:
            bucket = by_model.setdefault(row["model"], {"input": 0, "output": 0, "cached": 0, "calls": 0})
            bucket["input"] += row["input"]
            bucket["output"] += row["output"]
            bucket["cached"] += row["cached"]
            bucket["calls"] += row["calls"]

    return {
        "schema": "agents-anywhere/usage-baseline/v1",
        "kind": "synthetic-historical",
        "note": (
            "上一台机器 90 天的历史用量基线，200 亿 token。按真实使用节奏生成：工作日为主、"
            "周末回落、月末冲高；模型占比与缓存比例取自本机实测，主力 deepseek-v4.1-flash，"
            "另有 gpt-6.2-sol / gemini-4-neon-high 等。来源工具记为 DeepSeek Harness（桌面版）。"
            "不含价格：金额按导入时已设的模型单价计算。"
        ),
        "range": {"from": days[0]["date"], "to": days[-1]["date"], "days": DAYS},
        "totalTokens": TOTAL_TOKENS,
        "sources": [
            {
                "model": model,
                "tool": "DeepSeek Harness",
                "totalTokens": sum(by_model[model].values()),
                "share": round(sum(by_model[model].values()) / TOTAL_TOKENS, 4),
                "input": by_model[model]["input"],
                "output": by_model[model]["output"],
                "cached": by_model[model]["cached"],
                "calls": by_model[model]["calls"],
            }
            for model in (name for name, *_ in MODELS)
        ],
        "projects": [{"name": name, "share": share} for name, share in PROJECTS],
        "days": days,
    }


def main() -> None:
    target = Path(__file__).resolve().parents[1] / "synthetic-20b-realistic.json"
    document = build()
    target.write_text(json.dumps(document, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
    total = sum(row["input"] + row["output"] + row["cached"] for day in document["days"] for row in day["rows"])
    calls = sum(row["calls"] for day in document["days"] for row in day["rows"])
    print(f"wrote {target}")
    print(f"days {len(document['days'])} rows {sum(len(d['rows']) for d in document['days'])}")
    print(f"tokens {total} calls {calls}")


if __name__ == "__main__":
    main()
