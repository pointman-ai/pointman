"""A fake node for core's tests (MB-355: the Python node is gone, the Rust node in node/ is the only one).

It's on the stream as the Rust node is, taking core's wakes (`agent.wake`, `agent.prompt`, `agent.stop`, and
`agent.run`, so core wakes agents that aren't resident too) and spawn jobs, and it answers with core's own
routes under /v1/node, as node/src/wakes.rs, runs.rs and spawns.rs do. Nothing runs: a test says how each run
goes. What the Rust node does with a wake (its command line, sessions, MCP config) is tested in node/."""

import queue
import threading
import time

import pytest
from fastapi.testclient import TestClient

from messageboard.server import agent_registry, board, db, names, waking
from messageboard.server.app import create_app
from tests.test_server import make_token
from tests.stream_wire import Typed

KINDS = ["agent.wake", "agent.prompt", "agent.stop", "agent.run", "spawn", "despawn", "rename_agent"]
HARNESSES = ("claude", "codex")      # spawning.TYPES: both harnesses core knows, unless a test says otherwise


class FakeNode:
    """A node on core's stream for one machine. Commands come in on a thread of their own; take() hands
    them out by kind and does what the Rust node does when it gets one."""

    def __init__(self, http, headers, data, machine="studio", kinds=KINDS, harnesses: tuple[str, ...] = HARNESSES):
        """`harnesses`: the harnesses it says it has (node/src/harnesses.rs), as a protocol-2 node always does."""
        self.http, self.headers, self.data, self.machine, self.kinds = http, headers, data, machine, kinds
        self.got: queue.Queue = queue.Queue()
        self.held: list[dict] = []           # taken from the stream, not yet asked for
        self.tokens: dict[str, str] = {}     # spawned agents' board tokens, as its token files hold them
        self._ws = http.websocket_connect("/v1/stream", headers=headers)
        self.ws = Typed(self._ws.__enter__())       # protocol 2: stream.proto's frames (tests/stream_wire.py)
        self.ws.send_json({"t": "hello", "protocol": 2, "node": f"{machine}-rs", "machine": machine,
                           "version": "0.1.0", "kinds": kinds,
                           "harnesses": [{"id": n, "version": "", "how": "cask"} for n in harnesses]})
        assert self.ws.receive_json()["t"] == "welcome"
        threading.Thread(target=self._read, daemon=True).start()

    def say_harnesses(self, harnesses: list[str]) -> None:
        """The harnesses installed here changed (`pm add codex`): an update says which, with all it offers, as the
        node's does (an update is the whole offer)."""
        self.ws.send_json({"t": "update", "kinds": self.kinds, "harnesses": [{"id": n, "version": "1.0.0", "how": "pointman"}
                                                                           for n in harnesses]})

    def _read(self):
        while True:
            try:
                m = self.ws.receive_json()
            except Exception:  # noqa: BLE001 - the stream closed
                return
            if m.get("t") == "command":
                self.got.put(m)

    def close(self):
        self._ws.__exit__(None, None, None)

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()

    def take(self, kind: str | None = None, timeout: float = 10, fail: str | None = None,
             result: dict | None = None) -> dict:
        """The next command (of `kind`, if given), done as the Rust node does it: a wake, prompt or stop is
        reported done ("started"); a spawn gets the agent's token and says it's ready, which closes the job
        in core; a despawn or rename is done. With `fail`, the job fails with that message (and `result`) instead."""
        deadline = time.time() + timeout
        while True:
            cmd = next((c for c in self.held if kind is None or c["kind"] == kind), None)
            if cmd:
                self.held.remove(cmd)
                break
            try:
                self.held.append(self.got.get(timeout=max(0.0, deadline - time.time())))
            except queue.Empty:
                raise AssertionError(f"no {kind or 'command'} from core; {self.queued()}") from None
        if fail:
            self.report(cmd["id"], "failed", fail, result)
        elif cmd["kind"] == "spawn":
            rid = cmd["id"]
            token = self.http.post(f"/v1/node/agent/spawns/{rid}/token", headers=self.headers).json()["token"]
            self.tokens[cmd["params"]["handle"]] = token
            cmd["ready"] = self.http.post(f"/v1/node/agent/spawns/{rid}/ready", headers=self.headers).json()
        elif cmd["kind"] == "rename_agent":
            p = cmd["params"]
            if p["old"] in self.tokens:
                self.tokens[p["new"]] = self.tokens.pop(p["old"])
            self.report(cmd["id"], "done", f"@{p['old']} is @{p['new']} now")
        elif cmd["kind"] == "despawn":
            self.tokens.pop(cmd["params"]["handle"], None)
            self.report(cmd["id"], "done", "despawned")
        else:
            self.report(cmd["id"], "done", "started")
        return cmd

    def quiet(self, seconds: float = 1.0) -> None:
        """Nothing for this node for a while: core's wakes look on every change, well within that."""
        try:
            cmd = self.got.get(timeout=seconds)
        except queue.Empty:
            return
        raise AssertionError(f"core sent {cmd}")

    def report(self, rid: int, status: str, message: str = "", result: dict | None = None) -> None:
        r = self.http.patch(f"/v1/node/requests/{rid}", headers=self.headers,
                            json={"status": status, "message": message, **({"result": result} if result else {})})
        assert r.status_code == 200, r.text

    def run(self, run_id: int, **fields) -> dict:
        """What the node says of a run: its steps as it works (activity, steps), then how it ended (status,
        summary, error, cost_usd), as runs.rs does."""
        r = self.http.patch(f"/v1/node/runs/{run_id}", headers=self.headers, json=fields)
        assert r.status_code == 200, r.text
        return r.json()

    def finish(self, run_id: int, status: str = "done", **fields) -> dict:
        return self.run(run_id, status=status, **({"summary": "Replied in the channel.", "cost_usd": 0.02}
                                                  if status == "done" else {}) | fields)

    def queued(self) -> str:
        """What core had queued, so a failure says why."""
        conn = db.connect(self.data / "board.db")
        try:
            jobs = [(r["id"], r["kind"], r["status"], r["machine"]) for r in conn.execute(
                f"SELECT id, kind, status, {names.machine_named('machine_id')} FROM requests ORDER BY id")]
            wakes = [dict(r) for r in conn.execute("SELECT * FROM core_wakes")]
        finally:
            conn.close()
        return f"requests {jobs}; core_wakes {wakes}; held {[c['kind'] for c in self.held]}"


def on_node(data, handle: str, machine: str = "studio", folder: str | None = None, harness: str = "claude",
            model: str | None = None, **settings) -> None:
    """An agent woken on `machine`, as core keeps it once the Rust node has set it up (spawning.ready): on
    the wake list, with its folder, harness and model in core's registry; `settings` (behaviors, limits,
    resident, …) as a person sets them in the apps."""
    conn = db.connect(data / "board.db")
    try:
        with db.transaction(conn):
            mid = conn.execute("SELECT id FROM members WHERE handle = ?", (handle,)).fetchone()[0]
            conn.execute("UPDATE members SET wake = 1, wake_machine_id = ? WHERE id = ?", (names.machine_number(conn, machine), mid))
            agent_registry.from_spawn(conn, mid, machine, folder or f"~/{handle}", harness, model)
            if settings:
                row = agent_registry.check(settings)
                conn.execute(f"UPDATE agent_settings SET {', '.join(f'{k} = ?' for k in row)} WHERE member_id = ?",
                             (*row.values(), mid))
    finally:
        conn.close()


def pending(data) -> dict[str, list[dict]]:
    """What's waiting to wake each agent on the wake list, as core's wakes read it (board.pending_wakes),
    without the posts they only move past, and up to one its router may still answer for (waking.held)."""
    conn = db.connect(data / "board.db")
    try:
        return {h: ready(items) for h, items in board.pending_wakes(conn).items()}
    finally:
        conn.close()


def ready(items: list[dict]) -> list[dict]:
    out: list[dict] = []
    for i in items:
        if i.get("held"):
            break
        if not i.get("skip"):
            out.append(i)
    return out


def open_run(data, handle: str, message_id: int, session_id: str | None = None,
             taken_through: int | None = None) -> int:
    """A run of `handle`'s for a post, as core's wake opens one (waking.create_run), for tests about what a
    running agent does rather than how it woke."""
    conn = db.connect(data / "board.db")
    try:
        with db.transaction(conn):
            m = conn.execute("SELECT id FROM members WHERE handle = ?", (handle,)).fetchone()
            trigger = conn.execute("SELECT id, channel_id, in_thread FROM messages WHERE id = ?",
                                   (message_id,)).fetchone()
            return waking.create_run(conn, m[0], dict(trigger), session_id, taken_through)
    finally:
        conn.close()


@pytest.fixture
def world(tmp_path, monkeypatch):
    """Core waking agents (MB_CORE_WAKES, over the stream), @james, and @scene, woken on studio, where a
    fake node is on the stream."""
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    monkeypatch.setenv("MB_CORE_WAKES", "1")
    data = tmp_path / "server"
    with TestClient(create_app(data)) as http:
        mac = make_token(data, "mac", "daemon", "agent")
        james = make_token(data, "james", "member", "human")
        scene = make_token(data, "scene", "member", "agent")
        on_node(data, "scene", "studio", "~/scene-project")
        with FakeNode(http, mac, data) as node:
            yield {"http": http, "client": http, "james": james, "mac": mac, "scene": scene, "node": node,
                   "tmp": tmp_path, "data": data}


def general(http, headers):
    return next(c["id"] for c in http.get("/api/channels", headers=headers).json() if c.get("name") == "general")


def post(http, headers, channel: int, body: str, in_thread: int | None = None) -> dict:
    """A post in a channel, or a reply in in_thread's thread there, as `mb post` sends it."""
    r = http.post(f"/api/channels/{channel}/messages", headers=headers,
                  json={"body": body, **({"in_thread": in_thread} if in_thread else {})})
    assert r.status_code == 200, r.text
    return r.json()


def channel(data, name: str, by: str, body: str | None = None, workspace_id: int = 1) -> int:
    """A new channel named `name`, made by @by (who's in it), with `body` as its first post if given, as CreateChannel
    makes one: its id."""
    conn = db.connect(data / "board.db")
    try:
        with db.transaction(conn):
            who = board.member_by_handle(conn, by)["id"]
            cid = board.create_channel(conn, workspace_id, name, who)
            if body:
                board.post(conn, cid, who, body)
        return cid
    finally:
        conn.close()


def posts_in(http, data, headers, channel: int) -> list[dict]:
    """A channel's posts and its threads' replies, oldest first, each as GET /api/messages/{id} gives it."""
    conn = db.connect(data / "board.db")
    try:
        ids = [r[0] for r in conn.execute("SELECT id FROM messages WHERE channel_id = ? AND deleted = 0 ORDER BY id",
                                          (channel,))]
    finally:
        conn.close()
    return [http.get(f"/api/messages/{i}", headers=headers).json() for i in ids]


def kept(data, sql: str, *args):
    """One value from core's database."""
    conn = db.connect(data / "board.db")
    try:
        row = conn.execute(sql, args).fetchone()
        return row[0] if row else None
    finally:
        conn.close()

