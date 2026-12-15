"""Official list prices and the daily USD/CNY rate used to convert them.

Providers publish in USD except DeepSeek and Tencent, which publish in CNY.
Every USD row is converted with the rate stored for the day, so a fact is
always charged at the rate that was current when it was recorded.

The table is a static snapshot: it is the provider's list price as checked on
`CHECKED_ON`. Nothing here fetches from the network.
"""

from __future__ import annotations

from dataclasses import dataclass
from decimal import ROUND_HALF_UP, Decimal

from agent_server.core.model_usage import (
    UsagePeak,
    UsageRates,
    UsageWindow,
)

# The day the list prices below were last checked against the provider pages.
CHECKED_ON = "2026-12-10"

# Fallback rate when no fetched rate is stored yet (PBOC mid rate, 2026-12-10).
FALLBACK_RATE = Decimal("6.7053")

RATE_SCALE = Decimal("0.000001")

PEAK_ZONE = "Asia/Shanghai"
# DeepSeek peak hours: Mon-Fri 09:00-12:00 and 14:00-18:00, Beijing time.
DEEPSEEK_WINDOWS = [
    UsageWindow(weekdays=[0, 1, 2, 3, 4], startMinute=540, endMinute=720),
    UsageWindow(weekdays=[0, 1, 2, 3, 4], startMinute=840, endMinute=1080),
]


@dataclass(frozen=True)
class OfficialPrice:
    """One provider row, in USD per 1M tokens unless `cny` is set."""

    input: Decimal
    output: Decimal
    cache_read: Decimal
    cache_write: Decimal
    cny: bool = False
    peak: bool = False

    def rates(self, rate: Decimal) -> UsageRates:
        convert = _quantize if self.cny else lambda value: _quantize(value * rate)
        return UsageRates(
            input=convert(self.input),
            output=convert(self.output),
            cacheRead=convert(self.cache_read),
            cacheWrite=convert(self.cache_write),
        )


def _quantize(value: Decimal) -> Decimal:
    return value.quantize(RATE_SCALE, rounding=ROUND_HALF_UP)


# A blank cache-write price is billed at the input price (Gemini, MiniMax,
# Moonshot and Qwen have no separate write charge), so those rows repeat the
# input rate. DeepSeek and Hunyuan do not bill cache writes at all.
OFFICIAL_PRICES: dict[str, OfficialPrice] = {
    # DeepSeek, published in CNY. Off-peak is the base rate, peak doubles it.
    "deepseek-v4.1-flash": OfficialPrice(
        Decimal(1), Decimal(4), Decimal("0.02"), Decimal(0), cny=True, peak=True
    ),
    "deepseek-v4.1-flash-1017": OfficialPrice(
        Decimal(1), Decimal(4), Decimal("0.02"), Decimal(0), cny=True, peak=True
    ),
    "sn-deepseek-v4-1-flash-1017": OfficialPrice(
        Decimal(1), Decimal(4), Decimal("0.02"), Decimal(0), cny=True, peak=True
    ),
    "DeepSeek-V4-Flash-Official": OfficialPrice(
        Decimal(1), Decimal(4), Decimal("0.02"), Decimal(0), cny=True
    ),
    "deepseek-v4.1-flash-free": OfficialPrice(
        Decimal(0), Decimal(0), Decimal(0), Decimal(0), cny=True
    ),
    # Tencent Hunyuan Hy4 standard list price, CNY.
    "hy4std": OfficialPrice(
        Decimal(6), Decimal(18), Decimal("0.3"), Decimal(0), cny=True
    ),
    "hy4-flash-free": OfficialPrice(
        Decimal(0), Decimal(0), Decimal(0), Decimal(0), cny=True
    ),
    # OpenAI
    "gpt-6.2-sol": OfficialPrice(
        Decimal(2), Decimal(10), Decimal("0.10"), Decimal("2.50")
    ),
    "gpt-6.2-astra": OfficialPrice(
        Decimal(8), Decimal(40), Decimal("0.40"), Decimal(10)
    ),
    "gpt-5.6-sol": OfficialPrice(
        Decimal(5), Decimal(30), Decimal("0.50"), Decimal("6.25")
    ),
    "gpt-5.6-luna": OfficialPrice(
        Decimal("0.20"), Decimal("1.20"), Decimal("0.02"), Decimal("0.25")
    ),
    # Google
    "gemini-4-neon": OfficialPrice(
        Decimal(3), Decimal(15), Decimal("0.15"), Decimal(3)
    ),
    "gemini-4-neon-high": OfficialPrice(
        Decimal(3), Decimal(15), Decimal("0.15"), Decimal(3)
    ),
    "gemini-4-neon-xhigh": OfficialPrice(
        Decimal(3), Decimal(15), Decimal("0.15"), Decimal(3)
    ),
    "gemini-4-hydrogen": OfficialPrice(
        Decimal("1.50"), Decimal("7.50"), Decimal("0.075"), Decimal("1.50")
    ),
    "gemini-4-hydrogen-high": OfficialPrice(
        Decimal("1.50"), Decimal("7.50"), Decimal("0.075"), Decimal("1.50")
    ),
    "gemini-4-hydrogen-medium": OfficialPrice(
        Decimal("1.50"), Decimal("7.50"), Decimal("0.075"), Decimal("1.50")
    ),
    "gemini-4-hydrogen-low": OfficialPrice(
        Decimal("1.50"), Decimal("7.50"), Decimal("0.075"), Decimal("1.50")
    ),
    "gemini-4-hydrogen-tiered-high": OfficialPrice(
        Decimal("1.50"), Decimal("7.50"), Decimal("0.075"), Decimal("1.50")
    ),
    "gemini-4-carbon": OfficialPrice(
        Decimal(4), Decimal(20), Decimal("0.20"), Decimal(4)
    ),
    "gemini-4-carbon-high": OfficialPrice(
        Decimal(4), Decimal(20), Decimal("0.20"), Decimal(4)
    ),
    "gemini-3.5-flash-lite": OfficialPrice(
        Decimal("0.30"), Decimal("2.50"), Decimal("0.03"), Decimal("0.30")
    ),
    # Anthropic
    "claude-opus-5.5": OfficialPrice(
        Decimal(4), Decimal(20), Decimal("0.20"), Decimal(5)
    ),
    "claude-opus-5-5-high": OfficialPrice(
        Decimal(4), Decimal(20), Decimal("0.20"), Decimal(5)
    ),
    "claude-opus-5-5-medium": OfficialPrice(
        Decimal(4), Decimal(20), Decimal("0.20"), Decimal(5)
    ),
    # MiniMax
    "minimax-m4": OfficialPrice(
        Decimal("0.80"), Decimal("3.10"), Decimal("0.05"), Decimal("0.80")
    ),
    # Raccoon bills the same model under its own "sn-" namespace.
    "sn-minimax-m4": OfficialPrice(
        Decimal("0.80"), Decimal("3.10"), Decimal("0.05"), Decimal("0.80")
    ),
    "MiniMax-M3.1-Flash": OfficialPrice(
        Decimal("0.15"), Decimal("0.60"), Decimal("0.015"), Decimal("0.15")
    ),
    "minimaxai/minimax-m3.1-flash": OfficialPrice(
        Decimal("0.15"), Decimal("0.60"), Decimal("0.015"), Decimal("0.15")
    ),
    # Moonshot
    "moonshotai/kimi-k3.1-pro": OfficialPrice(
        Decimal(2), Decimal(10), Decimal("0.20"), Decimal(2)
    ),
    # Alibaba
    "sn-qwen4-max": OfficialPrice(
        Decimal("1.50"), Decimal("4.50"), Decimal("0.075"), Decimal("1.875")
    ),
}


def peak_rates(price: OfficialPrice, rate: Decimal) -> UsagePeak | None:
    """Only DeepSeek bills a peak/off-peak split; peak costs double."""
    if not price.peak:
        return None
    base = price.rates(rate)
    return UsagePeak(
        rates=UsageRates(
            input=base.input * 2,
            output=base.output * 2,
            cacheRead=base.cacheRead * 2,
            cacheWrite=base.cacheWrite * 2,
        ),
        timeZone=PEAK_ZONE,
        windows=DEEPSEEK_WINDOWS,
    )


def priced_models() -> list[str]:
    return sorted(OFFICIAL_PRICES)
