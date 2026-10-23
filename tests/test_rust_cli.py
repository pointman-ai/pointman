"""The Rust `pointman` calls core's /v1 (node/src/cli/api.rs). Every path it lists in PATHS, and it
calls no other, must be a route core serves with that method, so the two can't drift apart (MB-114;
James, thread 2255 [2919])."""

import re
from pathlib import Path

from messageboard.server.v1.common import reset_limits
from tests.test_board import env  # noqa: F401  (env is a fixture)

API = Path(__file__).resolve().parents[1] / "node/src/cli/api.rs"


def cli_paths() -> list[tuple[str, str]]:
    text = API.read_text()
    start = text.index("pub const PATHS")
    # /v1, and /next/v1: the calls from the .proto files until the switch (TYPES-4)
    return re.findall(r'\("([A-Z]+)", "((?:/next)?/v1/[^"]*)"\)', text[start:text.index("];", start)])


def test_every_path_the_rust_cli_calls_is_served(env):
    paths = cli_paths()
    assert len(paths) >= 8
    missing = []
    for method, path in paths:
        # without a token: a route core serves says who are you (401); one it doesn't, 404 or 405. Each
        # call starts with a full allowance of tokenless calls, which allows 20 in a row (FAILED_AUTH)
        reset_limits()
        r = env["client"].request(method, re.sub(r"\{[^}]*\}", "1", path), json={} if method != "GET" else None)
        if r.status_code != 401:
            missing.append(f"{method} {path}: {r.status_code}")
    assert not missing, f"node/src/cli/api.rs calls what core doesn't serve: {missing}"
