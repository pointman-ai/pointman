"""Each pane open now as this core process's relay holds it (panes.Relay's Live), copied into the database for the Rust
core (crates/pointman-core), which can't see this process's memory: whether its node is away, and the format and title
its node said. A pane with no row reads as Python's with no Live: opening, with its own row's format and title.

Written only when one of them changes (its node's opened or title, its node gone, its claim, the panes a restarted core
holds again), never per frame, each with this process's count, so a write that lands late never undoes a newer one.
A starting core clears its own rows (node_streams.py's CORE), and a pane's close drops every core's, so a dead core's
last only until its panes close; a reader takes a pane's newest row, and only for a pane still open. Python reads its
own memory, never this. No triggers: it's out of the change feed (pg.py)."""

from __future__ import annotations

from . import db
from .node_streams import CORE


def put(conn, pid: int, n: int, away: bool, fmt: str | None, title: str | None) -> None:
    """A pane's state now, as the n-th of this process's copies: kept unless a later one is there, or it has closed."""
    conn.execute("""INSERT INTO pane_live (core, pane_id, n, away, format, title, at)
                    SELECT ?, ?, ?, ? <> 0, ?, ?, ? WHERE EXISTS (SELECT 1 FROM panes WHERE id = ? AND closed_at IS NULL)
                    ON CONFLICT (core, pane_id) DO UPDATE SET n = excluded.n, away = excluded.away,
                        format = excluded.format, title = excluded.title, at = excluded.at
                    WHERE pane_live.n < excluded.n""",
                 (CORE, pid, n, int(away), fmt, title, db.now(), pid))


def drop(conn, pid: int) -> None:
    """A pane closed: every core's rows for it."""
    conn.execute("DELETE FROM pane_live WHERE pane_id = ?", (pid,))


def started(conn) -> None:
    """This core process starts holding no pane: what it held before it last stopped goes."""
    conn.execute("DELETE FROM pane_live WHERE core = ?", (CORE,))
