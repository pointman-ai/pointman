"""The stream's nodes copied for the Rust core (node_streams.py): a row per node on this process's stream, written
on its hello, an update that changes its extensions or harnesses, and its close; cleared when this core starts; out
of the change feed."""

import time
from types import SimpleNamespace

import pytest
from fastapi.testclient import TestClient

from messageboard.server import db, node_streams
from messageboard.server.app import create_app
from tests.test_stream import HELLO, connect, core  # noqa: F401  (a fixture)

HARNESSES = [{"id": "claude", "version": "2.1.0", "how": "pointman"}]

pytestmark = pytest.mark.both_cores     # the stream opens on the Rust core too (tests/both_cores.py)


def rows(data) -> list[dict]:
    conn = db.connect(data / "board.db")
    try:
        return [dict(r) for r in conn.execute("SELECT * FROM node_streams ORDER BY conn_id")]
    finally:
        conn.close()


def until(check, seconds=5.0):
    end = time.monotonic() + seconds
    while not (got := check()) and time.monotonic() < end:
        time.sleep(0.02)
    return got


def test_a_node_on_the_stream_is_copied_while_it_is_there(core, monkeypatch):  # noqa: F811
    c, data = core["c"], core["data"]
    writes = []
    said = node_streams.said
    changed = node_streams.changed
    monkeypatch.setattr(node_streams, "said", lambda conn, node: (writes.append(node.conn_id), said(conn, node)))
    monkeypatch.setattr(node_streams, "changed", lambda conn, node: (writes.append(node.conn_id), changed(conn, node)))
    with connect(c, core["mac"], {**HELLO, "harnesses": HARNESSES}) as (ws, welcome):
        assert welcome["t"] == "welcome"
        [row] = rows(data)
        assert (row["core"], row["token_name"], row["machine"]) == (node_streams.CORE, "mac", "studio")
        assert row["harnesses"] == '[{"id": "claude", "version": "2.1.0", "how": "pointman"}]'
        assert row["extensions"] == "[]" and row["kinds"] == '["node_ping"]' and len(writes) == 1
        # what it takes changes: copied (its pane.open decides Today's sections); its harnesses change: copied
        ws.send_json({"t": "update", "kinds": ["node_ping", "rescan"], "harnesses": HARNESSES})
        assert until(lambda: rows(data)[0]["kinds"] == '["node_ping", "rescan"]')
        ws.send_json({"t": "update", "kinds": ["node_ping", "rescan"], "harnesses": HARNESSES})   # nothing changed
        ws.send_json({"t": "update", "kinds": ["node_ping"], "harnesses": [],
                      "extensions": [{"id": "resolve", "version": "1", "state": "running"}]})
        assert until(lambda: rows(data)[0]["harnesses"] == "[]")
        assert rows(data)[0]["extensions"] == '[{"id": "resolve", "version": "1", "state": "running"}]'
        assert rows(data)[0]["kinds"] == '["node_ping"]' and len(writes) == 3
    assert until(lambda: rows(data) == [])                     # closed: gone
    # an update whose thread finishes after the close (its stream cancelled meanwhile) never brings it back
    conn = db.connect(data / "board.db")
    try:
        gone = SimpleNamespace(conn_id=row["conn_id"], extensions=[], harnesses=HARNESSES, kinds=[])
        node_streams.changed(conn, gone)
    finally:
        conn.close()
    assert rows(data) == []


def test_a_starting_core_clears_only_its_own_rows(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    with TestClient(create_app(tmp_path)):
        pass
    conn = db.connect(tmp_path / "board.db")
    try:
        for who in (node_streams.CORE, "another-core"):
            conn.execute("""INSERT INTO node_streams (core, conn_id, token_name, machine, bound, workspace_id,
                                                      extensions, harnesses, since)
                            VALUES (?, 'c1', 'mac', 'studio', 1, 1, '[]', '[]', 0)""", (who,))
    finally:
        conn.close()
    with TestClient(create_app(tmp_path)):
        assert [r["core"] for r in rows(tmp_path)] == ["another-core"]


def test_it_is_out_of_the_change_feed(core):  # noqa: F811
    conn = db.connect(core["data"] / "board.db")
    try:
        triggers = [r[0] for r in conn.execute(
            "SELECT tgname FROM pg_trigger WHERE tgrelid = 'node_streams'::regclass AND NOT tgisinternal")]
        others = conn.execute("SELECT count(*) FROM pg_trigger WHERE tgname = 'mb_changed'").fetchone()[0]
    finally:
        conn.close()
    assert triggers == [] and others > 100           # every other table still has its own


def test_a_rollbacks_trigger_goes_at_the_next_start(tmp_path, monkeypatch):
    """An earlier image's loop gives every table mb_changed, this one too; the next start of this one drops it."""
    monkeypatch.setenv("MB_STORAGE", "local")
    with TestClient(create_app(tmp_path)):
        pass
    conn = db.connect(tmp_path / "board.db")
    try:
        conn.execute("CREATE TRIGGER mb_changed AFTER INSERT OR UPDATE OR DELETE ON node_streams "
                     "FOR EACH STATEMENT EXECUTE FUNCTION mb_changed()")
    finally:
        conn.close()
    with TestClient(create_app(tmp_path)):
        conn = db.connect(tmp_path / "board.db")
        try:
            assert conn.execute("SELECT count(*) FROM pg_trigger WHERE tgrelid = 'node_streams'::regclass "
                                "AND NOT tgisinternal").fetchone()[0] == 0
        finally:
            conn.close()
