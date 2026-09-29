"""Settings from the environment: MB_<NAME>, or the older DAILIES_<NAME>."""

import os


def env(name: str, default: str | None = None) -> str | None:
    return os.environ.get(f"MB_{name}", os.environ.get(f"DAILIES_{name}", default))
