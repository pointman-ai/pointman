"""The Rust core's routes (crates/pointman-core/rust-calls and rust-stream, shipped in core's image): every line is one
the board's forward and the deploy read."""

import re
from pathlib import Path

from messageboard.typed import rust
from tests.test_rust_posts import POSTS_CALLS

ROUTES = Path(__file__).parents[1] / "crates/pointman-core"


def test_every_rust_calls_line_is_read_by_the_board_and_the_deploy():
    # one plain method per line: the deploy refuses anything else, and the board's forward (rust.LINE) skips it
    lines = (ROUTES / "rust-calls").read_text().splitlines()
    bad = [n for n in lines if n.strip() and not n.startswith("#") and not rust.LINE.match(n.strip())]
    assert not bad, bad
    assert set(POSTS_CALLS.splitlines()) <= set(lines), "test_rust_posts routes lines the edge doesn't"


def test_every_rust_stream_line_is_a_kind_for_nodes_or_apps():
    lines = (ROUTES / "rust-stream").read_text().splitlines()
    assert not [n for n in lines if not re.fullmatch(r"(#.*|(node|app) [a-z]+)?", n)]
