"""What tokens would cost at API list prices, for the telemetry board. Not what anyone pays: the
board's sessions run on Claude Code's subscription login, so these say what the same work would
cost on the API.

USD per million tokens, from Anthropic's pricing page (platform.claude.com/docs/en/about-claude/
pricing), 2 October 2026. Cache writes are priced at the 5-minute rate: the usage the machines
report doesn't say which writes were for the hour-long cache (2x input, not 1.25x). Fast mode, data
residency and batch discounts aren't counted. A model not here isn't priced (summary() names it).
"""

from __future__ import annotations

import re

AS_OF = "2 October 2026"

# model (without "claude-" and any date) -> (input, 5-minute cache write, cache read, output)
PRICES: dict[str, tuple[float, float, float, float]] = {
    "fable-5-1": (10, 12.50, 0.25, 50),
    "mythos-5-1": (10, 12.50, 0.25, 50),
    "fable-5": (10, 12.50, 1.00, 50),
    "mythos-5": (10, 12.50, 1.00, 50),
    # 5.6: cache reads are 5% of input (Anthropic's models page)
    "opus-5-6": (4, 5.00, 0.20, 20),
    "opus-5-5": (4, 5.00, 0.20, 20),
    "opus-5": (5, 6.25, 0.50, 25),
    "opus-4-8": (5, 6.25, 0.50, 25),
    "opus-4-7": (5, 6.25, 0.50, 25),
    "opus-4-6": (5, 6.25, 0.50, 25),
    "opus-4-5": (5, 6.25, 0.50, 25),
    "opus-4-1": (15, 18.75, 1.50, 75),
    "opus-4": (15, 18.75, 1.50, 75),
    "sonnet-5-6": (2, 2.50, 0.10, 10),
    "sonnet-5-5": (2, 2.50, 0.10, 10),
    "sonnet-5": (2, 2.50, 0.20, 10),
    "sonnet-4-6": (3, 3.75, 0.30, 15),
    "sonnet-4-5": (3, 3.75, 0.30, 15),
    "sonnet-4": (3, 3.75, 0.30, 15),
    "haiku-4-5": (1, 1.25, 0.10, 5),
    "haiku-3-5": (0.80, 1.00, 0.08, 4),
}


def key(model: str) -> str:
    """claude-haiku-4-5-20251001 -> haiku-4-5; claude-opus-5-5[1m] -> opus-5-5."""
    name = re.sub(r"\[.*?\]$", "", (model or "").strip().lower()).removeprefix("claude-")
    return re.sub(r"-\d{8}$", "", name)


def api_usd(model: str, input: int, output: int, cache_read: int, cache_write: int) -> float | None:
    """What these tokens would cost at API list prices, or None for a model with no price here."""
    p = PRICES.get(key(model))
    if p is None:
        return None
    return (input * p[0] + cache_write * p[1] + cache_read * p[2] + output * p[3]) / 1e6
