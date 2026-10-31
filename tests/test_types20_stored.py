"""TYPES-20: a board from before the {id, name} Refs keeps pointman.v1 JSON with today's ids (`{"value": x}`) in three
columns; core's first start moves each onto the Refs (typed/storedrefs.py, from db._migrate_data), a second start moves
nothing, and the typed calls read them back with both halves of each Ref."""

import json
import time
from types import SimpleNamespace

import pytest
from fastapi.testclient import TestClient
from google.protobuf import json_format

from messageboard.server import approvals, db, names, panes, spawning
from messageboard.server.app import create_app
from messageboard.typed import refs, storedrefs
from pointman.v1 import blocks_pb2, extensions_service_pb2
from tests.fake_waker import KINDS, FakeNode, kept
from tests.test_agent_profiles import profile_files, to_catalogue
from tests.test_board import channel_id, env  # noqa: F401  (a fixture)
from tests.test_dependencies import V1, health, index  # noqa: F401  (a fixture)
from tests.test_device_network import pin
from tests.test_panes import PR, core  # noqa: F401  (a fixture)
from tests.test_server import make_token
from tests.test_terminals import device, device_key, sign

NEXT = "/v1/workspaces/ws_1"


def moved(conn, column: str) -> tuple[int, int, int]:
    got = storedrefs.move(conn)[column]
    return got["seen"], got["moved"], got["bad"]


def member(conn, handle: str) -> int:
    return conn.execute("SELECT id FROM members WHERE handle = ?", (handle,)).fetchone()["id"]


def test_the_walk_moves_old_ids_by_the_descriptor_and_leaves_structs_and_new_refs():
    B = blocks_pb2.Block.DESCRIPTOR
    install = extensions_service_pb2.InstallExtensionRequest.DESCRIPTOR
    # an id is the Ref's id; a machine's name (not shaped as an id) its name
    assert storedrefs.moved(B, {"list": {"items": [{"id": "a", "who": {"value": "mem_7"}}]}}) == \
        ({"list": {"items": [{"id": "a", "who": {"id": "mem_7"}}]}}, True)
    assert storedrefs.moved(install, {"nodes": [{"value": "studio"}, {"value": "machine_4"}]}) == \
        ({"nodes": [{"name": "studio"}, {"id": "machine_4"}]}, True)
    # an object's own id was its XId; a oneof ref's id and name; an ItemRef's level
    assert storedrefs.moved(B, {"ask": {"permission": {"id": {"value": "perm_3"}}}}) == \
        ({"ask": {"permission": {"id": "perm_3"}}}, True)
    grant = storedrefs.request_of("POST", "/v1/workspaces/ws_1/agents/ux2/extensions:grant")
    assert storedrefs.moved(grant, {"agent": {"handle": "@ux2"}}) == ({"agent": {"name": "ux2"}}, True)
    assert storedrefs.moved(grant, {"agent": {"id": {"value": "mem_9"}}}) == ({"agent": {"id": "mem_9"}}, True)
    # what's on the Refs already, a Struct's `value`, and words that say it are left as they are
    same = [{"list": {"items": [{"who": {"id": "mem_7", "name": "scene"}}]}},
            {"chart": {"type": "TYPE_TABLE", "data": {"columns": ["value"], "rows": [[{"value": "x"}]]}}},
            {"text": {"markdown": '{"value": "mem_7"}'}}]
    for b in same:
        assert storedrefs.moved(B, b) == (b, False)
    assert storedrefs.request_of("GET", "/v1/workspaces/ws_1/extensions/x:install") is None


def test_a_posts_old_block_rows_move_once_and_read_back_on_the_refs(env):  # noqa: F811
    c, james = env["client"], env["james"]
    post = c.post(f"/api/channels/{channel_id(c, james, 'general')}/messages", json={"body": "Who's on it"},
                  headers=james).json()
    conn = db.connect(env["data"] / "board.db")
    try:
        jid = member(conn, "james")
        # as main kept them: today's ids, compact
        rows = {"list": {"list": {"items": [{"id": "r1", "title": "Review", "who": {"value": f"mem_{jid}"}}]}},
                "chart": {"chart": {"type": "TYPE_TABLE", "title": "Values",
                                    "data": {"columns": ["value"], "rows": [[{"value": "mem_1"}]]}}}}
        for i, (family, body) in enumerate(rows.items(), start=1):
            conn.execute("INSERT INTO post_blocks (message_id, parent_id, slot, position, family, body) "
                         "VALUES (?, NULL, '', ?, ?, ?)", 
                         (post["id"], i, family, json.dumps(body, separators=(",", ":"))))
        chart_was = conn.execute("SELECT body FROM post_blocks WHERE family = 'chart'").fetchone()["body"]

        assert moved(conn, "post_blocks.body") == (2, 1, 0)           # both hold {"value": …}; the chart's is a Struct's
        assert moved(conn, "post_blocks.body") == (1, 0, 0)           # the next start: nothing (the chart's looked at)
        assert json.loads(conn.execute("SELECT body FROM post_blocks WHERE family = 'list'").fetchone()["body"]) == \
            {"list": {"items": [{"id": "r1", "title": "Review", "who": {"id": f"mem_{jid}"}}]}}
        assert conn.execute("SELECT body FROM post_blocks WHERE family = 'chart'").fetchone()["body"] == chart_was
    finally:
        conn.close()

    got = c.get(f"{NEXT}/posts/post_{post['id']}", headers=james)
    assert got.status_code == 200, got.text
    blocks = got.json()["post"]["blocks"]
    assert [next(k for k in b if k not in ("id", "name")) for b in blocks] == ["text", "list", "chart"]
    assert blocks[1]["list"]["items"][0]["who"] == {"id": f"mem_{jid}", "name": "james"}     # filled on the way out
    assert blocks[2]["chart"]["data"]["rows"] == [[{"value": "mem_1"}]]


def test_a_typed_panes_old_snapshot_moves_once_and_reads_back_on_the_refs(core):  # noqa: F811
    conn = db.connect(core["data"] / "board.db")
    try:
        jid, t = member(conn, "james"), time.time()
        old = {"blocks": [{"name": "h", "text": {"markdown": "PR 42"}},
                          {"name": "who", "list": {"items": [{"id": "a", "title": "Review",
                                                              "who": {"value": f"mem_{jid}"}}]}}]}
        panes.save_snapshot(conn, jid, panes.key_of("github", "view", PR), "blocks", "PR 42", old, t)
        # today's block dicts (each says its `type`) and a board are no Blocks: left, the board holding {"value": …}
        today = {"blocks": [{"type": "stat", "id": "n", "label": "Nodes", "value": "2"}]}
        board = {"board": {"value": {"value": 1}}}
        panes.save_snapshot(conn, jid, "today", "blocks", None, today, t)
        panes.save_snapshot(conn, jid, "board", "board", None, board, t)

        assert moved(conn, "pane_snapshots.content") == (2, 1, 0)
        assert moved(conn, "pane_snapshots.content") == (1, 0, 0)
        assert panes.snapshot(conn, jid, "today")["content"] == today
        assert panes.snapshot(conn, jid, "board")["content"] == board

        # as GetPane reads a typed snapshot's blocks (typed/panes.py), filled on the way out (refs.called)
        stored = panes.snapshot(conn, jid, panes.key_of("github", "view", PR))["content"]["blocks"]
        got = [refs.fill(json_format.ParseDict(b, blocks_pb2.Block(), ignore_unknown_fields=True),
                         SimpleNamespace(c=conn, w=SimpleNamespace(id=1), p=None)) for b in stored]
        assert [b.WhichOneof("family") for b in got] == ["text", "list"]
        who = got[1].list.items[0].who
        assert (who.id, who.name) == (f"mem_{jid}", "james")
    finally:
        conn.close()


@pytest.fixture
def phone(tmp_path, monkeypatch, index):  # noqa: F811
    """Core with studio's node (macOS, the loupe profile's catalogue), and James with his phone's key."""
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    data = tmp_path / "server"
    with TestClient(create_app(data)) as c:
        james, mac = make_token(data, "james", "admin"), make_token(data, "mac", "agent")
        device(data, "james")
        c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [
            {"session_id": "S-studio", "name": "x", "cwd": "/tmp", "status": "idle", "pid": 1}]})
        health(c, mac, "studio")
        to_catalogue(data, profile_files())
        k, public = device_key()
        r = c.post("/v1/me/devices", headers=james, json={"device": {"label": "iPhone", "name": "iphone", "key": public,
                                                                     "kind": "KIND_MOBILE"}})
        assert r.status_code == 201, r.text
        pin(c, mac, r.json()["device"]["fingerprint"])
        with FakeNode(c, mac, data, kinds=[*KINDS, spawning.PROFILE_KIND]):
            yield SimpleNamespace(c=c, james=james, data=data, key=k, fp=r.json()["device"]["fingerprint"])


def test_allow_replays_an_old_setup_plan_moved_onto_the_refs(phone):
    """A setup card asked for before the Refs keeps InstallExtension's body as `{"nodes": [{"value": "studio"}]}`; once
    moved, Allow's install goes through (no 400) and studio gets the job."""
    w = phone
    install = {"method": "POST", "path": f"{V1}/extensions/loupe:install"}
    setup = {"profile": "loupe", "version": "0.3.0", "agent": "ux2", "machine": "studio", "rules": [],
             "capabilities": [], "needs": []}
    conn = db.connect(w.data / "board.db")
    try:
        names.machine_number(conn, "studio")
        with db.transaction(conn):           # as main asked for it
            aid = approvals.ask_setup(conn, workspace_id=1, person_id=member(conn, "james"), machine="studio",
                                      asked_by="james", command="/spawn ux2 studio ~/agents/ux2 --profile loupe",
                                      summary="Set up @ux2", setup=setup,
                                      plan=[{**install, "body": {"nodes": [{"value": "studio"}]}}])["id"]
        assert moved(conn, "approvals.plan") == (1, 1, 0)
        assert moved(conn, "approvals.plan") == (0, 0, 0)
    finally:
        conn.close()
    assert json.loads(kept(w.data, "SELECT plan FROM approvals WHERE id = ?", aid)) == \
        [{**install, "body": {"nodes": [{"name": "studio"}]}}]

    got = w.c.get(f"{NEXT}/approvals/apr_{aid}", headers=w.james)
    assert got.status_code == 200, got.text
    a = got.json()["approval"]
    assert a["plan"] == [{**install, "body": {"nodes": [{"name": "studio"}]}}]
    fields = {"op": "approval", "id": a["id"], "request_sha256": a["requestSha256"], "ws": "ws_1",
              "machine": ", ".join(m["name"] for m in a["machines"])}
    r = w.c.post(f"{NEXT}/approvals/{a['id']}:approve", headers=w.james, json={"signed": sign(w.key, w.fp, **fields)})
    assert r.status_code == 200, r.text
    done = r.json()["approval"]
    assert done["state"] == "STATE_DONE" and [(x["method"], x["path"], x["status"]) for x in done["calls"]] == [
        ("POST", install["path"], 200)]
    conn = db.connect(w.data / "board.db")
    try:                                     # loupe, after what it needs
        assert [json.loads(r["params"])["id"] for r in conn.execute(
            "SELECT params FROM requests WHERE kind = 'extension.install' AND machine_id = "
            "(SELECT id FROM machines WHERE name = 'studio') ORDER BY id")] == \
            ["opendesign", "loupe"]
    finally:
        conn.close()
