"""A board moving to another core (core_move, `pointman core move`): frozen, reads answer and every write transaction is
refused; moved, every call and stream says where; unfrozen, as before. Both cores answer the same (both_cores)."""
import threading
import time

import psycopg
import pytest
from starlette.testclient import WebSocketDenialResponse

from messageboard import cli
from messageboard.server import db, pg
from messageboard.server.v1.common import ApiError
from tests import both_cores
from tests.test_board import call, env  # noqa: F401  (env is a fixture)
from tests.test_stream import HELLO, connect, core  # noqa: F401  (core is a fixture)

pytestmark = pytest.mark.both_cores     # GetMe and UpdateMe: the Rust core answers them too

NAME = {"changes": {"name": "James B"}}
NEW = "https://new.example"


def move(data, *args):
    cli.main(["core", "move", *args, "--data", str(data)])


def waiting(c) -> None:
    """Until some statement waits on a lock."""
    for _ in range(100):
        if c.execute("SELECT 1 FROM pg_locks WHERE NOT granted").fetchone():
            return
        time.sleep(0.05)
    pytest.fail("nothing waited on a lock")


def test_frozen_reads_answer_and_writes_are_refused_until_unfrozen(env, capsys):
    c, james, scene = env["client"], env["james"], env["scene"]
    move(env["data"], "freeze")
    assert capsys.readouterr().out == "the board: moving\n"
    assert c.get("/v1/me", headers=james).status_code == 200
    r = c.patch("/v1/me", json=NAME, headers=james)
    assert (r.status_code, r.json()["error"]["code"], r.headers["retry-after"]) == (409, "moving", "60")
    assert r.headers["x-pointman-core"] == both_cores.CORE          # (the core under test answered)
    text, err = call(c, scene, "create_channel", name="cuts", blocks=["first"])      # an MCP tool too
    assert err and "the board is moving to another core" in text
    move(env["data"], "unfreeze")
    assert capsys.readouterr().out == "the board: as usual\n"
    assert c.patch("/v1/me", json=NAME, headers=james).status_code == 200


def test_a_write_waiting_on_the_lock_while_a_freeze_commits_is_refused(env):
    """The state is read after the writer lock, in a statement of its own: one read with the lock would see the board
    as it was when the statement began, before the freeze committed."""
    c, james, got = env["client"], env["james"], []
    with psycopg.connect(db.postgres_url(env["data"] / "board.db"), autocommit=True) as freeze:
        freeze.execute("BEGIN")
        freeze.execute(f"SELECT pg_advisory_xact_lock({pg.WRITER_LOCK})")
        freeze.execute("INSERT INTO core_move (id, state, at) VALUES (1, 'moving', 0)")
        writer = threading.Thread(target=lambda: got.append(c.patch("/v1/me", json=NAME, headers=james)))
        writer.start()
        waiting(freeze)             # on the writer lock
        freeze.execute("COMMIT")
        writer.join(10)
    assert got[0].status_code == 409, got[0].text


def test_moved_every_call_says_where_until_unfrozen(env):
    c, james = env["client"], env["james"]
    for wrong in ([], ["http://new.example"], ["http://localhost@evil.example"]):    # where to, over https
        with pytest.raises(SystemExit):
            move(env["data"], "moved", *wrong)
    move(env["data"], "moved", NEW)
    for r in (c.get("/v1/me", headers=james), c.patch("/v1/me", json=NAME, headers=james),
              c.get("/api/channels", headers=james)):
        assert (r.status_code, r.headers["x-mb-moved-to"]) == (410, NEW), r.text
        assert r.headers["x-pointman-core"] == (both_cores.CORE if r.url.path == "/v1/me" else "python")
        assert r.json()["error"] == {"code": "moved", "message": f"the board moved to {NEW}", "movedTo": NEW}
    health = c.get("/api/health")
    assert (health.status_code, health.json(), health.headers["x-mb-moved-to"]) == (
        200, {"ok": False, "moved_to": NEW}, NEW)
    move(env["data"], "unfreeze")
    assert c.get("/v1/me", headers=james).status_code == 200


def test_a_node_on_the_stream_is_sent_away_and_its_handshake_told_where(core, monkeypatch):
    c, mac = core["c"], core["mac"]
    monkeypatch.setattr(pg, "MOVE_SECONDS", 0.05)
    with connect(c, mac) as (ws, welcome):
        assert welcome["t"] == "welcome"
        move(core["data"], "moved", NEW)
        with pytest.raises(Exception):      # closed (1012), a quiet node too: it connects again
            ws.receive_text()
    with pytest.raises(WebSocketDenialResponse) as denied:
        with c.websocket_connect("/v1/stream", headers=mac):
            pass
    assert (denied.value.status_code, denied.value.headers["x-mb-moved-to"]) == (410, NEW)


def test_a_write_outside_a_transaction_is_refused_while_moving_and_a_freeze_waits_for_one_under_way(env):
    """A write no transaction holds (pg Connection._alone) is refused while the board moves, but for presence and what
    people read (pg.WHILE_MOVING); a freeze returns only once one already past its check has landed."""
    path = env["data"] / "board.db"
    conn = db.connect(path)
    me = conn.execute("SELECT min(id) FROM members").fetchone()[0]
    with psycopg.connect(db.postgres_url(path), autocommit=True) as holder:
        holder.execute("BEGIN")
        holder.execute("SELECT 1 FROM members WHERE id = %s FOR UPDATE", (me,))     # the write waits on its row
        writer = threading.Thread(target=conn.execute, args=("UPDATE members SET name = 'Before' WHERE id = ?", (me,)))
        writer.start()
        waiting(holder)
        freeze = threading.Thread(target=pg.set_move, args=(conn, "moving"))
        freeze.start()
        freeze.join(0.5)
        assert freeze.is_alive()        # until the write under way lands
        holder.execute("COMMIT")
        writer.join(10)
        freeze.join(10)
    assert conn.execute("SELECT name FROM members WHERE id = ?", (me,)).fetchone()[0] == "Before"
    with pytest.raises(ApiError) as refused:
        conn.execute("UPDATE members SET name = 'After' WHERE id = ?", (me,))
    assert refused.value.code == "moving"
    conn.execute("UPDATE members SET last_seen = 1 WHERE id = ?", (me,))      # presence goes on
