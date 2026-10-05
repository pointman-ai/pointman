"""Settings from the environment: POINTMAN_<NAME>, else MB_<NAME>, else the older DAILIES_<NAME>.
POINTMAN_ first lets each machine move to the new names in its own time (MB-117); the old ones keep
working meanwhile."""

import os

PREFIXES = ("POINTMAN_", "MB_", "DAILIES_")


def env(name: str, default: str | None = None) -> str | None:
    for prefix in PREFIXES:
        if (value := os.environ.get(prefix + name)) is not None:
            return value
    return default
