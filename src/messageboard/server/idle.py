"""When core was last busy, and when it next has to run (sleeping cores: deploy/cells/provisioner.py, thread 9927).

A hosted workspace's core is stopped by its provisioner after it has had nothing to do for a while, and started
again by a request. The provisioner asks `GET /v1/health` on the core's own port, which then says more than "up":

- `idle_seconds`: how long since a request or a stream was last open (0 while any is);
- `streams`: nodes and apps connected on /v1/stream now (a core with one never sleeps);
- `next_due`: the earliest time core itself has something to do with nobody asking (epoch seconds, or null).

Only a request that reached the port directly gets those (no `X-Forwarded-For`, which Caddy puts on every request it
passes on): the port is bound to the host's 127.0.0.1, so what the internet sees is just `ok` and `version`.
"""

from __future__ import annotations

import time

from . import db, thread_status

PROBE = "/v1/health"     # the provisioner's own look: not itself a reason to stay awake


class Busy:
    """Requests and streams open now, and when the last one started or ended (app.state.busy)."""

    def __init__(self):
        self.open = 0
        self.last = time.monotonic()

    def idle_seconds(self) -> float:
        return 0.0 if self.open else time.monotonic() - self.last


class Watch:
    """ASGI middleware: counts every request and websocket into `busy`."""

    def __init__(self, app, busy: Busy):
        self.app = app
        self.busy = busy

    async def __call__(self, scope, receive, send):
        if scope["type"] not in ("http", "websocket") or scope["path"] == PROBE:
            return await self.app(scope, receive, send)
        busy = self.busy
        busy.open += 1
        busy.last = time.monotonic()
        try:
            await self.app(scope, receive, send)
        finally:
            busy.open -= 1
            busy.last = time.monotonic()


def next_due(conn, now: float | None = None) -> float | None:
    """The earliest time after now that core's own clock has something to do with nobody asking: a promised report
    that goes overdue (thread_status.remind), a spawn card that expires (spawn_folders.expire), a GitHub watch that
    falls due (github_watch.sync_once). What's already past was core's to do while it was awake."""
    now = db.now() if now is None else now
    due = []
    for sql in ("SELECT MIN(due_at) FROM github_watches WHERE done_at IS NULL AND due_at > ?",
                "SELECT MIN(deadline) FROM spawn_folders WHERE state = 'open' AND deadline > ?"):
        due.extend(r[0] for r in conn.execute(sql, (now,)) if r[0] is not None)
    for r in conn.execute("""SELECT meta FROM messages WHERE created_at > ? AND deleted = 0
                             AND meta LIKE '%"expect_by"%'""", (now - thread_status.RECENT,)):
        meta = db.loads(r[0], {}) or {}
        by = meta.get("expect_by")
        if by and by > now and not meta.get("reminded_at"):
            due.append(by)
    return min(due) if due else None
