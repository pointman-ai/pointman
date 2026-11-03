HALF_LIFE = {"channel": 7*86400, "item": 7*86400, "agent": 3*86400, "edge": 14*86400, "nav": 30*86400}
def decay(value: float, updated_at: float, now: float, half_life: float) -> float:
    return value * 2 ** (-(now - updated_at) / half_life)
def recency(t: float, now: float, half_life: float) -> float:
    return 2 ** (-(now - t) / half_life)
def nav_score(good: float, bad: float, prior_good: float = 1.0, prior_bad: float = 1.0) -> float:
    return (good + prior_good) / (good + bad + prior_good + prior_bad)
