"""Rehearse the move to the flatter board (MB-823, MB-828) on a copy of a board, never the board itself: core's
first start moves it (flatten.move, in pg.create_schema), and this prints the counts before and after, each person's
channels, and the checks (no old thread link left, no row naming a channel that isn't there).

Usage: uv run python scripts/rehearse_flatter_board.py '<the copy's database URL>'"""
import sys

from messageboard.server import flatten

if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(__doc__)
    out = flatten.rehearse(sys.argv[1])
    bad = out["checks"]["old_thread_links"] or out["checks"]["rows_without_a_channel"] \
        or not out["checks"]["posts_kept"] or not out["checks"]["threads_are_channels"]
    sys.exit(1 if bad else 0)
