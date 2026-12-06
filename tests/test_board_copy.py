"""A board's rows from one core to another (boardcopy.py, `pointman core move dump|load`): data only, into a new
frozen board, refusing what that board hasn't, and making nothing of the load's own."""
import hashlib
import io
import json
import re
import tarfile
import tempfile

import pytest
from fastapi import FastAPI, HTTPException, Request
from fastapi.testclient import TestClient

from messageboard import cli
from messageboard.server import boardcopy, db, pg, storage
from messageboard.server.app import create_app
from tests.test_board import channel_posts, env, new_channel, say  # noqa: F401  (env is a fixture)
from tests.test_core_move import move
from tests.test_server import make_token, upload


def rows(conn) -> dict:
    """Every row of every table a dump carries, and the sequences' values."""
    return {t: sorted(map(tuple, conn.execute(f'SELECT * FROM "{t}"')), key=repr) for t in pg.tables(conn)
            if t not in boardcopy.LEFT_OUT} | {"(sequences)": sorted(map(tuple, conn.execute(
                "SELECT sequencename, last_value FROM pg_sequences WHERE schemaname = current_schema()")))}


def test_a_frozen_board_s_rows_load_into_a_new_frozen_board_and_nothing_else_is_made(env, tmp_path):
    c, james, a, b, dump = env["client"], env["james"], env["data"], tmp_path / "b", tmp_path / "board.dump"
    ch = new_channel(c, james, "cuts", "first")["id"]
    say(c, james, ch, "second")
    upload(c, james, b"a file of its own")
    with pytest.raises(SystemExit, match="freeze the board first"):
        move(a, "dump", str(dump))
    move(a, "freeze")
    dump.write_text("an older file anyone reads")
    dump.chmod(0o644)
    move(a, "dump", str(dump))
    assert dump.stat().st_mode & 0o777 == 0o600
    with pytest.raises(SystemExit, match="freeze this board first"):
        move(b, "load", str(dump))
    move(b, "freeze")
    move(b, "load", str(dump))
    a_conn, b_conn = db.connect(a / "board.db"), db.connect(b / "board.db")
    assert rows(b_conn) == rows(a_conn)     # the same rows, and no event, wake or outbox row of the load's own
    assert b_conn.execute("SELECT count(*) FROM words_docs").fetchone()[0] > 0     # the words index rebuilt
    assert pg.move(b_conn)[0] == "moving"
    with pytest.raises(SystemExit, match="has posts"):
        move(b, "load", str(dump))
    move(b, "unfreeze")
    with TestClient(create_app(b)) as on_b:     # the same token there; new ids carry on after the board's
        assert [p["id"] for p in channel_posts(on_b, james, ch)] == [p["id"] for p in channel_posts(c, james, ch)]
        assert int(say(on_b, james, ch, "third")["id"].removeprefix("post_")) > max(
            int(p["id"].removeprefix("post_")) for p in channel_posts(c, james, ch))


def dump_of(path, manifest: dict) -> None:
    with tarfile.open(path, "w") as tar:
        body = json.dumps(manifest).encode()
        info = tarfile.TarInfo("manifest.json")
        info.size = len(body)
        tar.addfile(info, io.BytesIO(body))


@pytest.mark.parametrize("tables, says", [
    ({"nope": {"columns": ["x"], "rows": 0}}, "no table 'nope'"),
    ({"core_move": {"columns": ["id"], "rows": 0}}, "no table 'core_move'"),
    ({"members": {"columns": ["id", "evil"], "rows": 0}}, "no column ['evil']"),
])
def test_a_load_refuses_a_table_or_column_its_board_hasnt_and_changes_nothing(tmp_path, tables, says):
    b, dump = tmp_path / "b", tmp_path / "board.dump"
    dump_of(dump, {"version": 1, "tables": tables, "sequences": {}, "blobs": []})
    move(b, "freeze")
    was = rows(db.connect(b / "board.db"))
    with pytest.raises(SystemExit, match=re.escape(says)):
        move(b, "load", str(dump))
    assert rows(db.connect(b / "board.db")) == was


URL = "https://loft.pointman.network"


def fake_cloud(cell) -> tuple[FastAPI, dict]:
    """The cloud's import (MB-1086) as it's to answer, here: the cell is the board in `cell`, loaded as the
    provisioner will load it (frozen, then unfrozen), its secret the one sent up."""
    app, seen = FastAPI(), {"state": "waiting", "aborted": False}

    def signed(request: Request) -> None:
        if request.headers.get("authorization") != "Bearer acct":
            raise HTTPException(401)

    @app.get("/v1/workspaces/{name}")
    def workspace(name: str, request: Request):
        signed(request)
        return {"name": name, "url": URL, "role": "owner", "state": "ready"}

    @app.post("/v1/workspaces/{name}/imports")
    async def start(name: str, request: Request):
        signed(request)
        cell.mkdir(exist_ok=True)
        got = await request.json()
        (cell / "secret").write_text(seen.setdefault("secret", got["secret"]))
        seen["announced"] = (got["size"], got["sha256"])
        return {"id": "imp_1", "uploadUrl": seen.get("upload_url", "https://testserver/uploads/imp_1")}

    @app.put("/uploads/{imp}")
    async def put(imp: str, request: Request):
        assert "authorization" not in request.headers         # the account's sign-in stays with the cloud
        (cell / "in.dump").write_bytes(body := await request.body())
        assert seen["announced"] == (len(body), hashlib.sha256(body).hexdigest())    # what the cloud checks

    @app.post("/v1/workspaces/{name}/imports/{imp}:load")
    def load(name: str, imp: str, request: Request):
        signed(request)
        move(cell, "freeze")
        try:
            seen["report"] = boardcopy.load(db.connect(cell / "board.db"), cell / "in.dump", hosted=True)["report"]
            seen["state"] = "loaded"
        except SystemExit as e:
            seen.update(state="failed", error=str(e))
        move(cell, "unfreeze")

    @app.get("/v1/workspaces/{name}/imports/{imp}")
    def state(name: str, imp: str, request: Request):
        signed(request)
        return {"state": seen["state"], "error": seen.get("error"), "report": seen.get("report")}

    @app.post("/v1/workspaces/{name}/imports/{imp}:done")
    def done(name: str, imp: str, request: Request):
        signed(request)
        assert seen["state"] == "loaded"
        if seen.get("done_fails"):
            raise HTTPException(503)
        seen["state"] = "done"

    @app.post("/v1/workspaces/{name}/imports/{imp}:abort")
    def abort(name: str, imp: str, request: Request):
        signed(request)
        if seen["state"] == "done":     # nothing can empty a cell whose import is done
            raise HTTPException(404)
        seen["aborted"] = True
        if seen.get("abort_fails"):
            raise HTTPException(503)

    return app, seen


def move_to(a, cell, api):
    return cli.move_to(a, "loft", api, "acct",
                       lambda url, token: TestClient(create_app(cell), headers={"Authorization": f"Bearer {token}"}))


@pytest.fixture
def scratch(tmp_path, monkeypatch):
    """Where the move keeps its dump: empty again after it."""
    monkeypatch.setattr(tempfile, "tempdir", str(tmp_path / "tmp"))
    (tmp_path / "tmp").mkdir()
    yield tmp_path / "tmp"
    assert not any((tmp_path / "tmp").iterdir())


def test_a_board_moves_to_its_hosted_workspace_files_and_all_and_says_where(env, tmp_path, scratch, capsys):
    c, james, a, cell = env["client"], env["james"], env["data"], tmp_path / "cell"
    db.connect(a / "board.db").execute("INSERT INTO github_installations (id, workspace_id, account, created_at) "
                                       "VALUES (7, 1, 'acme', 0)")
    ch = new_channel(c, james, "cuts", "first")["id"]
    say(c, james, ch, "second")
    sha = upload(c, james, b"a file of its own")
    posts = [p["id"] for p in channel_posts(c, james, ch)]
    api, seen = fake_cloud(cell)
    with TestClient(api, base_url="https://testserver") as cloud:
        assert move_to(a, cell, cloud) == URL
    assert seen["secret"] == (a / "secret").read_text().strip() and not seen["aborted"]
    assert seen["state"] == "done"          # ended before the board says it moved: no abort can empty it now
    assert "  GitHub: 1 connection cleared; connect GitHub again in Settings" in capsys.readouterr().out
    r = c.get("/v1/me", headers=james)      # what this board's nodes and apps follow
    assert (r.status_code, r.headers["x-mb-moved-to"]) == (410, URL)
    with TestClient(create_app(cell)) as on_cell:
        assert [p["id"] for p in channel_posts(on_cell, james, ch)] == posts
    assert storage.LocalStorage(cell / "blobs").local_path(sha).read_bytes() == b"a file of its own"
    assert not db.connect(cell / "board.db").execute("SELECT 1 FROM tokens WHERE name LIKE 'move-loft-%'").fetchone()


def test_a_move_that_fails_leaves_the_board_as_it_was_and_the_import_aborted(env, tmp_path, scratch, capsys):
    c, james, a, cell = env["client"], env["james"], env["data"], tmp_path / "cell"
    with TestClient(create_app(cell)) as on_cell:      # a cell that has a board already
        new_channel(on_cell, make_token(cell, "jo", "member", "human"), "theirs", "hello")
    api, seen = fake_cloud(cell)
    seen["abort_fails"] = True          # and the cloud doesn't take the abort: said, and the board unfrozen all the same
    with TestClient(api, base_url="https://testserver") as cloud, \
            pytest.raises(SystemExit, match="stopped loading it into the cell.*has posts"):
        move_to(a, cell, cloud)
    assert seen["aborted"] and "didn't take the abort" in capsys.readouterr().out
    assert c.patch("/v1/me", json={"changes": {"name": "Still here"}}, headers=james).status_code == 200
    assert not db.connect(a / "board.db").execute("SELECT 1 FROM tokens WHERE name LIKE 'move-loft-%'").fetchone()


def test_a_move_the_cloud_wont_end_is_aborted_and_the_board_left_as_it_was(env, tmp_path, scratch):
    c, james, a, cell = env["client"], env["james"], env["data"], tmp_path / "cell"
    api, seen = fake_cloud(cell)
    seen["done_fails"] = True
    with TestClient(api, base_url="https://testserver") as cloud, \
            pytest.raises(SystemExit, match="stopped finishing the import"):
        move_to(a, cell, cloud)
    assert seen["aborted"]
    assert c.patch("/v1/me", json={"changes": {"name": "Still here"}}, headers=james).status_code == 200


def test_a_move_sends_the_secret_the_dump_and_a_token_only_sealed(env, tmp_path, scratch):
    """https, or plain http to this machine: the cloud (core's secret), the upload (the dump), the cell (a token)."""
    c, james, a, cell = env["client"], env["james"], env["data"], tmp_path / "cell"
    api, seen = fake_cloud(cell)
    with TestClient(api) as cloud, pytest.raises(SystemExit, match="the cloud must be an https"):
        move_to(a, cell, cloud)         # (http://testserver)
    seen["upload_url"] = "http://uploads.example/imp_1"
    with TestClient(api, base_url="https://testserver") as cloud, \
            pytest.raises(SystemExit, match="stopped sending it up.*upload address must be https"):
        move_to(a, cell, cloud)
    assert "in.dump" not in [p.name for p in cell.iterdir()]
    assert c.patch("/v1/me", json={"changes": {"name": "Still here"}}, headers=james).status_code == 200


def test_a_move_to_a_cell_older_than_this_board_is_refused_and_leaves_it_as_it_was(env, tmp_path, scratch):
    c, james, a, cell = env["client"], env["james"], env["data"], tmp_path / "cell"
    db.connect(a / "board.db").execute("ALTER TABLE members ADD COLUMN newer text")      # a core newer than the cell's
    api, seen = fake_cloud(cell)
    with TestClient(api, base_url="https://testserver") as cloud, \
            pytest.raises(SystemExit, match=re.escape("members has no column ['newer']")):
        move_to(a, cell, cloud)
    assert seen["aborted"]
    assert c.patch("/v1/me", json={"changes": {"name": "Still here"}}, headers=james).status_code == 200


def test_a_hosted_load_clears_what_the_old_core_acted_on_and_says_what_it_changed(env, tmp_path, capsys):
    """MB-1086's rule: the App's installations and the search outboxes cleared, workflows a webhook starts switched
    off (their senders still call the old core), the rest left on and listed; everything else as it came."""
    from tests.test_workflow_graph import G
    from messageboard.server import workflow_graph as graph

    c, james, a, b, dump = env["client"], env["james"], env["data"], tmp_path / "b", tmp_path / "board.dump"
    new_channel(c, james, "cuts", "first")
    for name, trigger in (("deploy-hook", ("t", "trigger.webhook", {})),
                          ("daily", ("t", "trigger.schedule", {"cron": "0 9 * * *"}))):
        g = G([trigger, ("s", "stop", {})], [["t.fire", "s.in"]])
        r = c.post(f"/v1/workspaces/ws_1/workflows/{name}:save", headers=james, json={"text": graph.dump(name, True, g)})
        assert r.status_code == 200, r.text
    a_conn = db.connect(a / "board.db")
    a_conn.execute("INSERT INTO github_installations (id, workspace_id, account, created_at) VALUES (7, 1, 'acme', 0)")
    assert a_conn.execute("SELECT count(*) FROM search_outbox").fetchone()[0] > 0
    move(a, "freeze")
    move(a, "dump", str(dump))
    move(b, "freeze")
    capsys.readouterr()
    move(b, "load", str(dump), "--hosted")
    said = json.loads(capsys.readouterr().out.strip().splitlines()[-1])["report"]
    assert said == ["GitHub: 1 connection cleared; connect GitHub again in Settings",
                    "Switched off, as their senders still call the old address: deploy-hook. Give each sender its new "
                    "address, then switch it on",
                    "Workflows still on: daily (schedule)"]
    b_conn = db.connect(b / "board.db")
    for t in boardcopy.HOSTED_CLEARED:
        assert b_conn.execute(f'SELECT count(*) FROM "{t}"').fetchone()[0] == 0, t
    assert dict(b_conn.execute("SELECT name, enabled FROM workflows").fetchall()) == {"deploy-hook": 0, "daily": 1}
    left = rows(b_conn)
    for t in (*boardcopy.HOSTED_CLEARED, "workflows"):
        left.pop(t)
    assert left == {t: v for t, v in rows(a_conn).items() if t not in (*boardcopy.HOSTED_CLEARED, "workflows")}
    with pytest.raises(SystemExit, match="for `load` only"):
        move(a, "dump", str(dump), "--hosted")
