"""A core on its own Postgres, beside its node, works with nothing set (MB-1010): it serves the nodes' stream and
wakes agents itself, and its Postgres stops when core does. Its node's key for secrets is approved on the board's
first start (the Rust core's --vault-key), so the node keeps its owner's settings and themes from then on. A core
given MB_DATABASE_URL (a hosted one) is as it was."""

import subprocess
import sys
import time

import pytest
from fastapi.testclient import TestClient

from messageboard.server import db, names, settings, waking
from messageboard.server.app import create_app
from tests import test_core_wakes as wakes
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token

SWITCHES = ("STREAM", "CORE_WAKES")


@pytest.fixture
def bare(monkeypatch):
    """Nothing set: no switch and no database, under any of the prefixes env() reads."""
    for name in (*SWITCHES, "DATABASE_URL"):
        for prefix in settings.PREFIXES:
            monkeypatch.delenv(prefix + name, raising=False)


def test_the_stream_and_core_waking_are_on_for_a_core_on_its_own_postgres(bare, monkeypatch):
    monkeypatch.setattr(db, "postgres_url_for", None)
    assert db.embedded() and all(settings.on(s) for s in SWITCHES)
    monkeypatch.setenv("MB_STREAM", "0")                            # still off when it's set off
    assert not settings.on("STREAM") and settings.on("CORE_WAKES")
    monkeypatch.delenv("MB_STREAM")
    monkeypatch.setenv("MB_DATABASE_URL", "postgresql://db/mb")     # hosted: off unless set, as before
    assert not db.embedded() and not any(settings.on(s) for s in SWITCHES)


@pytest.fixture
def local(tmp_path, monkeypatch, bare):
    """A core with nothing set, on its own Postgres (the tests' database stands in for it)."""
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setattr(db, "embedded", lambda: True)
    agents = [dict(wakes.AGENT)]
    monkeypatch.setattr(waking, "resident_agents", lambda conn, every=False: agents)
    with TestClient(create_app(tmp_path)) as c:
        mac = make_token(tmp_path, "mac", "agent")
        james = make_token(tmp_path, "james", "admin")
        make_token(tmp_path, "scene", "member", "agent")
        wakes.on_node(tmp_path, "scene", "studio")
        yield {"c": c, "mac": mac, "james": james, "data": tmp_path}


def test_a_node_takes_the_stream_and_core_wakes_an_agent_with_nothing_set(local):
    c, mac, james = local["c"], local["mac"], local["james"]
    ch = wakes.general(c, james)
    with wakes.node(c, mac) as ws:
        c.post(f"/api/channels/{ch}/messages", headers=james, json={"body": "warming up"})   # first sight: baseline
        time.sleep(0.3)
        c.post(f"/api/channels/{ch}/messages", headers=james, json={"body": "@scene relight the loft"})
        cmd = wakes.command(ws)
        assert cmd["kind"] == "agent.wake" and cmd["params"]["handle"] == "scene", wakes.queue(local, cmd)


def test_a_machine_keeps_its_owners_settings_and_themes_once_its_key_is_approved_on_a_local_core_too(env, monkeypatch):  # noqa: F811
    c, mac = env["client"], env["mac"]
    conn = db.connect(env["data"] / "board.db")
    token_id = conn.execute("SELECT id FROM tokens WHERE name = 'mac'").fetchone()[0]
    studio = names.machine_number(conn, "studio")
    conn.execute("INSERT INTO node_machines (token_id, machine_id, bound_at) VALUES (?, ?, ?)",
                 (token_id, studio, time.time()))
    monkeypatch.setattr(db, "embedded", lambda: True)
    for path in ("/v1/node/config", "/v1/node/themes"):     # nobody has approved its key: nobody's settings
        assert c.get(path, headers=mac).status_code == 404
    key = "A" * 43 + "="                                     # as the board's first start approves it (local.rs)
    conn.execute("""INSERT INTO machine_keys (machine_id, public_key, token_name, updated_at, approved_key,
                    approved_token_name, approved_at, approved_by) VALUES (?, ?, 'mac', ?, ?, 'mac', ?, ?)""",
                 (studio, key, time.time(), key, time.time(), "the board's first start"))
    for path in ("/v1/node/config", "/v1/node/themes"):
        r = c.get(path, headers=mac)
        assert r.status_code == 200, r.text
    r = c.put("/v1/node/config", headers=mac, json={"version": 0, "values": {"app.panes.terminal.on_exit": "retry"}})
    assert r.status_code == 200, r.text                     # and app.toml's edits reach core


def test_core_stops_its_own_postgres_when_it_stops(tmp_path, monkeypatch, bare):
    pytest.importorskip("pgserver")
    monkeypatch.setattr(db, "postgres_url_for", None)
    monkeypatch.setattr(db, "_embedded", {})
    monkeypatch.setattr(db, "_servers", {})
    db.postgres_url(tmp_path / "board.db")
    pgdata = tmp_path / "postgres"
    (server,) = db._servers.values()
    gone = subprocess.Popen([sys.executable, "-c", ""])     # a process that used it and died without stopping it
    gone.wait()
    server.global_process_id_list.get_and_add(gone.pid)
    assert (pgdata / "postmaster.pid").exists()
    db.stop_embedded()
    assert not (pgdata / "postmaster.pid").exists() and not db._servers


def test_a_core_on_its_database_url_stops_nothing_and_needs_no_pgserver(monkeypatch):
    monkeypatch.setattr(db, "_servers", {})
    monkeypatch.setitem(sys.modules, "psutil", None)            # as in hosted core's image: importing it fails
    monkeypatch.setitem(sys.modules, "pgserver", None)
    db.stop_embedded()


def test_core_refuses_to_start_beside_a_sqlite_board_postgres_lacks(tmp_path):
    """An old board still in board.db, with no board in Postgres, stops core rather than starting it empty."""
    (tmp_path / "board.db").write_bytes(b"SQLite format 3\x00")
    with pytest.raises(SystemExit, match="is a SQLite board and Postgres has none: start core c06e7fb7"):
        create_app(tmp_path)
